//! 目录树外观菜单使用持久化路径标识而非临时行下标。
use super::*;
use crate::ui::tree_preferences::{self as preferences, ColorTarget, Styles};

#[derive(Default)]
pub(super) struct ScriptMarkers {
    buffers: HashMap<PathBuf, (u64, u64, bool)>,
    entries: HashMap<PathBuf, (Option<std::time::SystemTime>, u64, bool, std::time::Instant)>,
    queued: std::collections::VecDeque<PathBuf>,
    running:
        HashMap<PathBuf, std::sync::mpsc::Receiver<(Option<std::time::SystemTime>, u64, bool)>>,
}
impl ScriptMarkers {
    pub(super) fn pending(&self) -> bool {
        !self.queued.is_empty() || !self.running.is_empty()
    }
    fn request(&mut self, path: &Path) {
        if self.running.contains_key(path)
            || self.queued.iter().any(|value| value == path)
            || self.entries.get(path).is_some_and(|(_, _, _, checked)| {
                checked.elapsed() < std::time::Duration::from_secs(2)
            })
        {
            return;
        }
        self.queued.push_back(path.to_path_buf());
        self.start();
    }
    fn start(&mut self) {
        while self.running.len() < 2 {
            let Some(path) = self.queued.pop_front() else {
                break;
            };
            let old = self
                .entries
                .get(&path)
                .map(|(modified, len, value, _)| (*modified, *len, *value));
            let (sender, receiver) = std::sync::mpsc::channel();
            let worker_path = path.clone();
            if mochi_core::foundation::work_pool::background()
                .spawn(move || {
                    let metadata = std::fs::metadata(&worker_path).ok();
                    let stamp = (
                        metadata.as_ref().and_then(|value| value.modified().ok()),
                        metadata.as_ref().map_or(0, |value| value.len()),
                    );
                    let value = old
                        .filter(|(modified, len, _)| (*modified, *len) == stamp)
                        .map(|(_, _, value)| value)
                        .unwrap_or_else(|| {
                            mochi_core::script_security::file_contains_script(&worker_path)
                        });
                    let _ = sender.send((stamp.0, stamp.1, value));
                })
                .is_ok()
            {
                self.running.insert(path, receiver);
            }
        }
    }
    pub(super) fn poll(&mut self) -> bool {
        let ready = self
            .running
            .iter()
            .filter_map(|(path, receiver)| match receiver.try_recv() {
                Ok(value) => Some((path.clone(), Some(value))),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some((path.clone(), None)),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            })
            .collect::<Vec<_>>();
        let mut changed = false;
        for (path, value) in ready {
            self.running.remove(&path);
            if let Some((modified, len, value)) = value {
                changed |= self
                    .entries
                    .get(&path)
                    .is_none_or(|(_, _, previous, _)| *previous != value);
                self.entries
                    .insert(path, (modified, len, value, std::time::Instant::now()));
            }
        }
        self.start();
        changed
    }
}

impl App {
    pub(super) fn tree_module(&self) -> &str {
        if self.shell.favorites_selected() {
            "favorites"
        } else {
            self.shell.scope_type_id().unwrap_or("knowledge-base")
        }
    }
    pub(super) fn open_sidebar_scope_menu(&mut self) {
        if self.shell.favorites_selected() || self.side.editing.is_some() {
            return;
        }
        let Some(ws) = self.shell.workspace() else {
            return;
        };
        let kind = self
            .shell
            .scope_type_id()
            .unwrap_or("knowledge-base")
            .to_owned();
        let hidden = preferences::hidden_libraries(&crate::ui::settings_values::text(
            preferences::HIDDEN_LIBRARIES_KEY,
            "[]",
        ));
        let name = ws
            .library_types
            .iter()
            .find(|t| t.id == kind)
            .map(|t| t.name.as_str())
            .unwrap_or(mochi_i18n::text("app.tree.default_library_type"));
        let mut items = vec![MenuItem::new(
            mochi_i18n::message("app.tree.all_library_type", &[("name", name.to_owned())]),
            MenuAction::LibraryScope(None, kind.clone()),
        )
        .icon(Icon::FOLDER)];
        if self.shell.focused_tree_folder().is_some() {
            items.insert(
                0,
                MenuItem::new(
                    mochi_i18n::text("app.tree.leave_folder"),
                    MenuAction::LeaveTreeFolder,
                )
                .icon(Icon::ARROW_LEFT),
            );
        }
        for (i, library) in ws
            .libraries
            .iter()
            .enumerate()
            .filter(|(_, library)| library.kind == kind && !hidden.contains(&library.id))
        {
            let mut item = MenuItem::new(
                &library.name,
                MenuAction::LibraryScope(Some(i), kind.clone()),
            );
            if self.shell.selected_library() == Some(i) {
                item = item.icon(Icon::CHECK);
            }
            items.push(item);
        }
        let Some(rect) = self.side.layout.rect_of(SidebarHit::Title) else {
            return;
        };
        self.overlays.menu = Some(Menu::open_at(
            items,
            rect.left,
            rect.bottom + 4.0,
            self.renderer.viewport(),
        ));
    }
    fn write_tree_preference(&mut self, key: &str, value: String) {
        let Some(descriptor) = app_settings::descriptor(key) else {
            return;
        };
        self.app_settings
            .write(descriptor, &SettingValue::Text(value));
        if let Err(error) = self.app_settings.flush() {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "app.tree_preferences.save_failed",
                    &[("error", error.to_string())],
                ),
            );
        }
        crate::ui::settings_values::load(&self.app_settings);
        self.invalidate_main();
    }
    fn reload_tree_preferences(&mut self) -> bool {
        if let Err(error) = self.settings.reload() {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "app.tree_preferences.reload_failed",
                    &[("error", error.to_string())],
                ),
            );
            return false;
        }
        crate::ui::settings_values::load(&self.app_settings);
        true
    }
    /// 重命名或移动后，让文件树颜色跟随新路径。
    pub(super) fn sync_tree_style_remaps(&mut self) {
        let remaps = self.shell.take_path_remaps();
        if remaps.is_empty() {
            return;
        }
        if let Some(session) = self.inline_diff.as_mut() {
            for (from, to) in &remaps {
                session.remap_path(from, to);
            }
        }
        let mut styles = Styles::read();
        let mut changed = false;
        for (from, to) in &remaps {
            changed |= styles.remap(from, to);
        }
        if changed && self.reload_tree_preferences() {
            // 重新读取，避免覆盖其他窗口刚写入的设置。
            let mut styles = Styles::read();
            for (from, to) in &remaps {
                styles.remap(from, to);
            }
            self.write_tree_preference(preferences::STYLES_KEY, styles.value());
        }
    }
    pub(super) fn set_tree_color(&mut self, path: &Path, target: ColorTarget, color: Option<u32>) {
        if !self.reload_tree_preferences() {
            return;
        }
        let mut styles = Styles::read();
        styles.set_color(path, target, color);
        self.write_tree_preference(preferences::STYLES_KEY, styles.value());
    }
    pub(super) fn toggle_tree_background_scope(&mut self, path: &Path, folders: bool) {
        if !self.reload_tree_preferences() {
            return;
        }
        let mut styles = Styles::read();
        styles.toggle_scope(path, folders);
        self.write_tree_preference(preferences::STYLES_KEY, styles.value());
    }
    pub(super) fn tree_current_color(path: &Path, target: ColorTarget) -> Option<u32> {
        let style = Styles::read().style(path);
        match target {
            ColorTarget::Background => style.background,
            ColorTarget::Text => style.text,
        }
    }
    pub(super) fn tree_color_items(path: &Path, target: ColorTarget) -> Vec<MenuItem<MenuAction>> {
        use super::color_picker::ColorChoices;
        Self::color_picker_items(
            if target == ColorTarget::Background {
                ColorChoices::Background
            } else {
                ColorChoices::Accent
            },
            Self::tree_current_color(path, target),
            MenuItem::new(
                mochi_i18n::text("app.tree.color.default"),
                MenuAction::SetTreeColor(path.to_path_buf(), target, None),
            ),
            MenuAction::SetTreeColor(path.to_path_buf(), target, None),
        )
    }
    pub(super) fn tree_scope_items(path: &Path) -> Vec<MenuItem<MenuAction>> {
        let style = Styles::read().style(path);
        [
            (
                "app.tree.scope.include_subfolders",
                true,
                style.include_folders,
            ),
            (
                "app.tree.scope.include_subfiles",
                false,
                style.include_files,
            ),
        ]
        .into_iter()
        .map(|(label, folders, checked)| {
            let mut item = MenuItem::new(
                mochi_i18n::text(label),
                MenuAction::ToggleTreeBackgroundScope(path.to_path_buf(), folders),
            );
            if checked {
                item = item.icon(Icon::CHECK);
            }
            item
        })
        .collect()
    }
    pub(super) fn set_library_hidden(&mut self, id: &str, hidden: bool) {
        if !self.reload_tree_preferences() {
            return;
        }
        let value = preferences::set_library_hidden(
            &crate::ui::settings_values::text(preferences::HIDDEN_LIBRARIES_KEY, "[]"),
            id,
            hidden,
        );
        self.write_tree_preference(preferences::HIDDEN_LIBRARIES_KEY, value);
        self.sync_hidden_libraries_to_shell();
        self.cancel_navigation_library_drag();
        self.nav.scroll = 0.0;
    }
    pub(super) fn sync_hidden_libraries_to_shell(&mut self) {
        let hidden = preferences::hidden_libraries(&crate::ui::settings_values::text(
            preferences::HIDDEN_LIBRARIES_KEY,
            "[]",
        ))
        .into_iter()
        .collect();
        self.shell.set_hidden_libraries(hidden);
    }
    pub(super) fn hidden_library_indices(&self) -> HashSet<usize> {
        let hidden = preferences::hidden_libraries(&crate::ui::settings_values::text(
            preferences::HIDDEN_LIBRARIES_KEY,
            "[]",
        ));
        self.shell
            .workspace()
            .map(|ws| {
                ws.libraries
                    .iter()
                    .enumerate()
                    .filter_map(|(index, library)| hidden.contains(&library.id).then_some(index))
                    .collect()
            })
            .unwrap_or_default()
    }
    pub(super) fn open_hidden_libraries(&mut self, rect: Rect) {
        let hidden = preferences::hidden_libraries(&crate::ui::settings_values::text(
            preferences::HIDDEN_LIBRARIES_KEY,
            "[]",
        ));
        let mut items = self
            .shell
            .workspace()
            .map(|ws| {
                ws.libraries
                    .iter()
                    .filter(|library| hidden.contains(&library.id))
                    .map(|library| {
                        MenuItem::new(
                            mochi_i18n::message(
                                "app.tree_preferences.show_library",
                                &[("name", library.name.clone())],
                            ),
                            MenuAction::SetLibraryHidden(library.id.clone(), false),
                        )
                        .icon(Icon::EYE)
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if items.is_empty() {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.tree_preferences.no_hidden_libraries"),
                    MenuAction::ManageHiddenLibraries,
                )
                .disabled(true),
            );
        }
        self.overlays.menu = Some(Menu::open_at(
            items,
            rect.left,
            rect.bottom + 4.0,
            self.renderer.viewport(),
        ));
    }
    pub(super) fn open_tree_module_icons(&mut self, rect: Rect) {
        let mut modules = self
            .shell
            .workspace()
            .map(|ws| {
                ws.library_types
                    .iter()
                    .filter(|module| module.id != navigation::HIDDEN_TYPE_ID)
                    .map(|module| (module.id.clone(), module.name.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        modules.push((
            "favorites".into(),
            mochi_i18n::text("app.sidebar.favorites").into(),
        ));
        let items = modules
            .into_iter()
            .map(|(id, name)| {
                let visible = preferences::show_module_icons(&id);
                let mut item = MenuItem::new(
                    mochi_i18n::message(
                        "app.tree_preferences.module_icon_visibility",
                        &[
                            ("name", name),
                            (
                                "visibility",
                                mochi_i18n::text(if visible {
                                    "app.tree_preferences.show_icons"
                                } else {
                                    "app.tree_preferences.hide_icons"
                                })
                                .to_owned(),
                            ),
                        ],
                    ),
                    MenuAction::SetTreeModuleIcons(id, !visible),
                );
                if visible {
                    item = item.icon(Icon::CHECK);
                }
                item
            })
            .collect();
        self.overlays.menu = Some(Menu::open_at(
            items,
            rect.left,
            rect.bottom + 4.0,
            self.renderer.viewport(),
        ));
    }
    pub(super) fn set_tree_module_icons(&mut self, module: &str, visible: bool) {
        if !self.reload_tree_preferences() {
            return;
        }
        let value = preferences::set_module_icons(
            &crate::ui::settings_values::text(preferences::MODULE_ICONS_KEY, "{}"),
            module,
            visible,
        );
        self.write_tree_preference(preferences::MODULE_ICONS_KEY, value);
    }
    pub(super) fn tree_script_paths(&mut self) -> HashSet<PathBuf> {
        if !crate::ui::settings_values::boolean(mochi_core::script_security::MARKERS_KEY, true) {
            return HashSet::new();
        }
        let mut paths = self
            .side
            .script_markers
            .entries
            .iter()
            .filter(|(_, (_, _, value, _))| *value)
            .map(|(path, _)| path.clone())
            .collect::<HashSet<_>>();
        for tab in self.shell.tabs() {
            if let (Some(path), Some(buffer)) = (tab.path(), tab.buffer()) {
                let stamp = (buffer.identity(), buffer.revision());
                let has_script = self
                    .side
                    .script_markers
                    .buffers
                    .get(path)
                    .filter(|(identity, revision, _)| (*identity, *revision) == stamp)
                    .map(|(_, _, value)| *value)
                    .unwrap_or_else(|| {
                        let value = mochi_core::script_security::contains_script(buffer.text());
                        self.side
                            .script_markers
                            .buffers
                            .insert(path.to_path_buf(), (stamp.0, stamp.1, value));
                        value
                    });
                if has_script {
                    paths.insert(path.to_path_buf());
                } else {
                    paths.remove(path);
                }
            }
        }
        paths
    }
    pub(super) fn request_tree_script_markers(&mut self, layout: &SidebarLayout) {
        if !crate::ui::settings_values::boolean(mochi_core::script_security::MARKERS_KEY, true) {
            return;
        }
        for (_, hit) in &layout.entries {
            let SidebarHit::Row(index) = hit else {
                continue;
            };
            if let Some(row) = self.shell.rows().get(*index).filter(|row| !row.is_dir) {
                self.side.script_markers.request(&row.path);
            }
        }
    }
}

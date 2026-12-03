//! 管理快捷导航缓存、点击分发和表单。首次加载或缓存失效时读取数据，缓存命中时复用内存模型。

use super::*;
use crate::ui::quick_navigation::{self as qn_ui, QuickNavHit};
use mochi_core::quick_navigation::{Item, Model, Service};

#[derive(Default)]
pub(super) struct QuickNavRuntime {
    pub(super) hits: Vec<(Rect, QuickNavHit)>,
    pub(super) group_parent: Option<String>,
    cache: Option<(PathBuf, std::result::Result<Model, String>)>,
}

impl QuickNavRuntime {
    pub(super) fn invalidate(&mut self) {
        self.cache = None;
    }

    fn ensure_loaded(&mut self, root: &Path) -> std::result::Result<&Model, &str> {
        let needs_load = self
            .cache
            .as_ref()
            .is_none_or(|(cached_root, _)| cached_root != root);
        if needs_load {
            let loaded = Service::new(root).load().map_err(|err| err.to_string());
            self.cache = Some((root.to_path_buf(), loaded));
        }
        match &self.cache.as_ref().expect("cache populated").1 {
            Ok(model) => Ok(model),
            Err(err) => Err(err.as_str()),
        }
    }
}

impl App {
    fn current_quick_nav_model(&mut self) -> Option<Model> {
        let root = self.shell.workspace()?.root.clone();
        self.quick_nav.ensure_loaded(&root).ok().cloned()
    }

    fn mutate_quick_nav<R>(
        &mut self,
        f: impl FnOnce(&Service, &mut Model) -> anyhow::Result<R>,
    ) -> Option<anyhow::Result<R>> {
        let root = self.shell.workspace()?.root.clone();
        let service = Service::new(&root);
        let base = match self.quick_nav.ensure_loaded(&root) {
            Ok(model) => Ok(model.clone()),
            Err(_) => service.load(),
        };
        let result = base.and_then(|mut model| {
            let out = f(&service, &mut model)?;
            self.quick_nav.cache = Some((root, Ok(model)));
            Ok(out)
        });
        if result.is_err() {
            self.quick_nav.invalidate();
        }
        Some(result)
    }

    /// 快捷导航的原生视图：命中缓存后全程零文件读取、零 JSON 反序列化。
    pub(super) fn paint_quick_navigation(&mut self, area: Rect, p: &Palette) {
        self.quick_nav.hits.clear();
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            crate::view::placeholder(
                &mut self.list,
                area,
                mochi_i18n::text("app.workspace.open_first"),
                p,
            );
            return;
        };
        let Ok(model) = self.quick_nav.ensure_loaded(&root).cloned() else {
            crate::view::placeholder(
                &mut self.list,
                area,
                mochi_i18n::text("app.quick_navigation.load_failed"),
                p,
            );
            return;
        };
        qn_ui::paint(&mut self.list, area, &model, p, &mut self.quick_nav.hits);
    }

    pub(super) fn on_quick_navigation_click(&mut self, x: f32, y: f32) {
        let hit = self
            .quick_nav
            .hits
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains(x, y))
            .map(|(_, hit)| hit.clone());
        let Some(hit) = hit else {
            return;
        };
        match hit {
            QuickNavHit::AddItem => self.open_quick_nav_dialog(false),
            QuickNavHit::AddGroup => self.open_quick_nav_dialog(true),
            QuickNavHit::ImportItem => self.import_quick_nav_file(),
            QuickNavHit::EditItem(id) => self.open_quick_nav_edit_dialog(&id),
            QuickNavHit::RenameGroup(id) => self.open_quick_nav_rename_group_dialog(&id),
            QuickNavHit::DeleteGroup(id) => self.open_quick_nav_delete_group_dialog(&id),
            QuickNavHit::ConfigureBrowser => self.open_quick_nav_browser_dialog(),
            QuickNavHit::MoveGroupToRoot(id) => {
                self.run_quick_nav_update("app.quick_navigation.move_group_failed", |s, m| {
                    s.move_group(m, &id, None)
                });
            }
            QuickNavHit::MoveItemToSelectedGroup(id) => {
                self.run_quick_nav_update("app.quick_navigation.move_shortcut_failed", |s, m| {
                    let dest = m
                        .groups
                        .iter()
                        .any(|g| g.id == m.ui.selected)
                        .then(|| m.ui.selected.clone());
                    s.move_item(m, &id, dest.as_deref())
                });
            }
            QuickNavHit::Select(selected) => {
                self.run_quick_nav_update("app.quick_navigation.save_state_failed", |s, m| {
                    m.ui.selected = selected;
                    s.save(m)
                });
            }
            QuickNavHit::Open(id) => self.open_quick_nav_item(&id, false),
            QuickNavHit::RunAsAdmin(id) => self.open_quick_nav_item(&id, true),
            QuickNavHit::ShowInFolder(id) => {
                if let Some(model) = self.current_quick_nav_model() {
                    let ok = model
                        .items
                        .iter()
                        .find(|item| item.id == id)
                        .is_some_and(|item| {
                            !item.source_path.trim().is_empty()
                                && platform::show_item_in_folder(&item.source_path)
                        });
                    if !ok {
                        self.show_global_error_in(
                            crate::ui::notifications::Category::System,
                            mochi_i18n::message(
                                "app.quick_navigation.locate_failed",
                                &[(
                                    "error",
                                    mochi_i18n::text(
                                        "app.quick_navigation.source_file_unavailable",
                                    )
                                    .to_owned(),
                                )],
                            ),
                        );
                    }
                }
            }
            QuickNavHit::ToggleFavorite(id) => {
                self.run_quick_nav_update("app.quick_navigation.update_shortcut_failed", |s, m| {
                    s.toggle_favorite(m, &id)
                });
            }
            QuickNavHit::Remove(id) => {
                self.run_quick_nav_update("app.quick_navigation.remove_shortcut_failed", |s, m| {
                    s.remove_item(m, &id)
                });
            }
            QuickNavHit::MoveItem(id, dir) => {
                self.run_quick_nav_update(
                    "app.quick_navigation.reorder_shortcut_failed",
                    |s, m| s.reorder_item(m, &id, dir),
                );
            }
            QuickNavHit::MoveGroup(id, dir) => {
                self.run_quick_nav_update("app.quick_navigation.reorder_group_failed", |s, m| {
                    s.reorder_group(m, &id, dir)
                });
            }
            QuickNavHit::SetSort(sort) => {
                self.run_quick_nav_update("app.quick_navigation.save_settings_failed", |s, m| {
                    m.settings.default_sort = sort;
                    s.save(m)
                });
            }
            QuickNavHit::SetLayout(layout) => {
                self.run_quick_nav_update("app.quick_navigation.save_settings_failed", |s, m| {
                    m.settings.appearance.layout = layout;
                    s.save(m)
                });
            }
            QuickNavHit::SetGridColumns(delta) => {
                self.run_quick_nav_update("app.quick_navigation.save_grid_failed", |s, m| {
                    m.settings.grid.columns =
                        (i16::from(m.settings.grid.columns) + i16::from(delta)).clamp(2, 10) as u8;
                    s.save(m)
                });
            }
            QuickNavHit::SetGridRows(delta) => {
                self.run_quick_nav_update("app.quick_navigation.save_grid_failed", |s, m| {
                    m.settings.grid.rows =
                        (i16::from(m.settings.grid.rows) + i16::from(delta)).clamp(2, 8) as u8;
                    s.save(m)
                });
            }
            QuickNavHit::ToggleField(field) => {
                self.run_quick_nav_update("app.quick_navigation.save_settings_failed", |s, m| {
                    match field.as_str() {
                        "icon" => {
                            m.settings.appearance.fields.icon = !m.settings.appearance.fields.icon
                        }
                        "name" => {
                            m.settings.appearance.fields.name = !m.settings.appearance.fields.name
                        }
                        "target" => {
                            m.settings.appearance.fields.target =
                                !m.settings.appearance.fields.target
                        }
                        "note" => {
                            m.settings.appearance.fields.note = !m.settings.appearance.fields.note
                        }
                        _ => return Ok(()),
                    }
                    s.save(m)
                });
            }
        }
    }

    fn run_quick_nav_update(
        &mut self,
        error_key: &'static str,
        f: impl FnOnce(&Service, &mut Model) -> anyhow::Result<()>,
    ) {
        if let Some(Err(error)) = self.mutate_quick_nav(f) {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(error_key, &[("error", error.to_string())]),
            );
        }
        self.invalidate_main();
    }

    fn import_quick_nav_file(&mut self) {
        let Some(path) = platform::pick_file(HWND(self.hwnd_raw as *mut _)) else {
            return;
        };
        let source_path = path.to_string_lossy().to_string();
        let target = if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("url"))
        {
            std::fs::read_to_string(&path)
                .ok()
                .and_then(|contents| {
                    contents
                        .lines()
                        .find_map(|line| line.trim().strip_prefix("URL=").map(str::to_owned))
                })
                .unwrap_or_else(|| source_path.clone())
        } else {
            source_path.clone()
        };
        let name = path
            .file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or(mochi_i18n::text("app.quick_navigation.default_name"))
            .to_owned();
        let kind = classify_quick_nav_target(&target);
        match self.mutate_quick_nav(|service, model| {
            let group_id = model
                .groups
                .iter()
                .any(|g| g.id == model.ui.selected)
                .then(|| model.ui.selected.clone());
            service.upsert_item(
                model,
                Item {
                    id: String::new(),
                    name,
                    target,
                    kind: kind.into(),
                    group_id,
                    note: String::new(),
                    arguments: Vec::new(),
                    working_directory: String::new(),
                    source_path,
                    favorite: false,
                    order: 0,
                    open_count: 0,
                    last_opened_at: None,
                    created_at: String::new(),
                    updated_at: String::new(),
                    background_color: None,
                    custom_icon: None,
                },
            )
        }) {
            Some(Ok(_)) => self.show_global_notice_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::text("app.quick_navigation.imported"),
            ),
            Some(Err(error)) => self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "app.quick_navigation.import_failed",
                    &[("error", error.to_string())],
                ),
            ),
            None => {}
        }
        self.invalidate_main();
    }

    fn open_quick_nav_item(&mut self, id: &str, as_admin: bool) {
        let result = self.mutate_quick_nav(|service, model| {
            let item = model
                .items
                .iter()
                .find(|item| item.id == id)
                .ok_or_else(|| {
                    anyhow::anyhow!(mochi_i18n::text("app.quick_navigation.shortcut_missing"))
                })?;
            if as_admin {
                if item.kind != "application" {
                    anyhow::bail!(
                        "{}",
                        mochi_i18n::text("app.quick_navigation.admin_only_for_apps")
                    );
                }
                if !platform::launch_shortcut_as_admin(
                    &item.target,
                    &item.arguments,
                    &item.working_directory,
                ) {
                    anyhow::bail!(
                        "{}",
                        mochi_i18n::text("app.quick_navigation.admin_start_rejected")
                    );
                }
            } else {
                let is_web =
                    item.target.starts_with("http://") || item.target.starts_with("https://");
                let opened = if is_web
                    && model.settings.browser.mode == "custom"
                    && !model.settings.browser.executable_path.trim().is_empty()
                {
                    platform::open_with_application(
                        &model.settings.browser.executable_path,
                        &item.target,
                        &item.arguments,
                        &item.working_directory,
                    )
                } else {
                    platform::launch_shortcut(
                        &item.target,
                        &item.arguments,
                        &item.working_directory,
                    )
                };
                if !opened {
                    anyhow::bail!(
                        "{}",
                        mochi_i18n::text("app.quick_navigation.system_open_failed")
                    );
                }
            }
            service.record_open(model, id)
        });
        let (ok_key, err_key) = if as_admin {
            (
                "app.quick_navigation.admin_start_requested",
                "app.quick_navigation.admin_start_failed",
            )
        } else {
            (
                "app.quick_navigation.opened",
                "app.quick_navigation.open_failed",
            )
        };
        match result {
            Some(Ok(())) => self.show_global_notice_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::text(ok_key),
            ),
            Some(Err(error)) => self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(err_key, &[("error", error.to_string())]),
            ),
            None => {}
        }
        self.invalidate_main();
    }

    pub(super) fn open_quick_nav_dialog(&mut self, group: bool) {
        if group {
            self.quick_nav.group_parent = self.current_quick_nav_model().and_then(|model| {
                model
                    .groups
                    .iter()
                    .any(|row| row.id == model.ui.selected)
                    .then_some(model.ui.selected)
            });
            let description = if self.quick_nav.group_parent.is_some() {
                mochi_i18n::text("app.quick_navigation.new_child_group_description")
            } else {
                mochi_i18n::text("app.quick_navigation.new_group_description")
            };
            self.overlays.dialog = Some(Dialog::prompt(
                mochi_i18n::text("app.quick_navigation.new_group_title"),
                description,
                TextField::localized("app.quick_navigation.group_name_placeholder"),
                vec![
                    DialogButton {
                        label: mochi_i18n::text("app.common.cancel").into(),
                        kind: ButtonKind::Ghost,
                        action: DialogAction::Dismiss,
                    },
                    DialogButton {
                        label: mochi_i18n::text("app.common.create").into(),
                        kind: ButtonKind::Primary,
                        action: DialogAction::QuickNavAddGroup,
                    },
                ],
                DialogAction::Dismiss,
            ));
        } else {
            self.quick_nav.group_parent = None;
            self.overlays.dialog = Some(Dialog::form(
                mochi_i18n::text("app.quick_navigation.new_shortcut_title"),
                mochi_i18n::text("app.quick_navigation.new_shortcut_description"),
                vec![
                    DialogField::new(
                        mochi_i18n::text("app.quick_navigation.field.target"),
                        TextField::localized("app.quick_navigation.shortcut_target_placeholder"),
                    ),
                    DialogField::new(
                        mochi_i18n::text("app.quick_navigation.field.name"),
                        TextField::localized("app.quick_navigation.default_name"),
                    ),
                ],
                vec![
                    DialogButton {
                        label: mochi_i18n::text("app.common.cancel").into(),
                        kind: ButtonKind::Ghost,
                        action: DialogAction::Dismiss,
                    },
                    DialogButton {
                        label: mochi_i18n::text("app.quick_navigation.add_shortcut").into(),
                        kind: ButtonKind::Primary,
                        action: DialogAction::QuickNavAddItem,
                    },
                ],
                DialogAction::Dismiss,
            ));
        }
        self.focus = Focus::Dialog;
    }

    /// 分别编辑快捷方式的名称、位置、备注和卡片背景色。
    pub(super) fn open_quick_nav_edit_dialog(&mut self, id: &str) {
        let Some(model) = self.current_quick_nav_model() else {
            return;
        };
        let Some(item) = model.items.iter().find(|item| item.id == id) else {
            return;
        };
        self.overlays.dialog = Some(Dialog::form(
            mochi_i18n::text("app.quick_navigation.edit_shortcut_title"),
            mochi_i18n::text("app.quick_navigation.edit_shortcut_description"),
            vec![
                DialogField::new(
                    mochi_i18n::text("app.quick_navigation.field.name"),
                    TextField::localized("app.quick_navigation.edit_shortcut_placeholder")
                        .with_text(&item.name),
                ),
                DialogField::new(
                    mochi_i18n::text("app.quick_navigation.field.target"),
                    TextField::localized("app.quick_navigation.shortcut_target_placeholder")
                        .with_text(&item.target),
                ),
                DialogField::new(
                    mochi_i18n::text("app.quick_navigation.field.note"),
                    TextField::localized("app.quick_navigation.note_placeholder")
                        .with_text(&item.note),
                ),
                DialogField::new(
                    mochi_i18n::text("app.quick_navigation.field.background_color"),
                    TextField::localized("app.quick_navigation.color_placeholder")
                        .with_text(item.background_color.as_deref().unwrap_or("")),
                ),
            ],
            vec![
                DialogButton {
                    label: mochi_i18n::text("app.common.cancel").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::Dismiss,
                },
                DialogButton {
                    label: mochi_i18n::text("app.common.save").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::QuickNavEditItem(id.to_owned()),
                },
            ],
            DialogAction::Dismiss,
        ));
        self.focus = Focus::Dialog;
    }

    pub(super) fn open_quick_nav_rename_group_dialog(&mut self, id: &str) {
        let Some(model) = self.current_quick_nav_model() else {
            return;
        };
        let Some(group) = model.groups.iter().find(|group| group.id == id) else {
            return;
        };
        self.overlays.dialog = Some(Dialog::prompt(
            mochi_i18n::text("app.quick_navigation.rename_group_title"),
            mochi_i18n::text("app.quick_navigation.rename_group_description"),
            TextField::localized("app.quick_navigation.group_name_placeholder")
                .with_text(&group.name),
            vec![
                DialogButton {
                    label: mochi_i18n::text("app.common.cancel").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::Dismiss,
                },
                DialogButton {
                    label: mochi_i18n::text("app.common.save").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::QuickNavRenameGroup(id.to_owned()),
                },
            ],
            DialogAction::Dismiss,
        ));
        self.focus = Focus::Dialog;
    }

    pub(super) fn open_quick_nav_delete_group_dialog(&mut self, id: &str) {
        self.overlays.dialog = Some(Dialog::confirm(
            mochi_i18n::text("app.quick_navigation.delete_group_title"),
            mochi_i18n::text("app.quick_navigation.delete_group_description"),
            None,
            vec![
                DialogButton {
                    label: mochi_i18n::text("app.common.cancel").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::Dismiss,
                },
                DialogButton {
                    label: mochi_i18n::text("app.quick_navigation.delete_group").into(),
                    kind: ButtonKind::Danger,
                    action: DialogAction::QuickNavDeleteGroup(id.to_owned()),
                },
            ],
            DialogAction::Dismiss,
        ));
        self.focus = Focus::Dialog;
    }

    /// 浏览器设置表单分别编辑打开方式和可执行文件路径。
    pub(super) fn open_quick_nav_browser_dialog(&mut self) {
        let Some(model) = self.current_quick_nav_model() else {
            return;
        };
        self.overlays.dialog = Some(Dialog::form(
            mochi_i18n::text("app.quick_navigation.browser_settings_title"),
            mochi_i18n::text("app.quick_navigation.browser_settings_description"),
            vec![
                DialogField::new(
                    mochi_i18n::text("app.quick_navigation.field.browser_mode"),
                    TextField::localized("app.quick_navigation.browser_mode_placeholder")
                        .with_text(&model.settings.browser.mode),
                ),
                DialogField::new(
                    mochi_i18n::text("app.quick_navigation.field.browser_path"),
                    TextField::localized("app.quick_navigation.browser_path_placeholder")
                        .with_text(&model.settings.browser.executable_path),
                ),
            ],
            vec![
                DialogButton {
                    label: mochi_i18n::text("app.common.cancel").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::Dismiss,
                },
                DialogButton {
                    label: mochi_i18n::text("app.common.save").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::QuickNavSetBrowser,
                },
            ],
            DialogAction::Dismiss,
        ));
        self.focus = Focus::Dialog;
    }

    pub(super) fn submit_quick_nav_add_item(&mut self) {
        let Some(dialog) = self.overlays.dialog.as_ref() else {
            return;
        };
        let target = dialog.field_text(0).trim().to_owned();
        let name = dialog.field_text(1).trim().to_owned();
        if target.is_empty() {
            if let Some(dialog) = self.overlays.dialog.as_mut() {
                dialog.error = mochi_i18n::text("app.quick_navigation.enter_url_or_path").into();
            }
            return;
        }
        let kind = classify_quick_nav_target(&target);
        let result = self.mutate_quick_nav(|service, model| {
            let selected_group = model
                .groups
                .iter()
                .any(|g| g.id == model.ui.selected)
                .then(|| model.ui.selected.clone());
            service.upsert_item(
                model,
                Item {
                    id: String::new(),
                    name,
                    target,
                    kind: kind.into(),
                    group_id: selected_group,
                    note: String::new(),
                    arguments: Vec::new(),
                    working_directory: String::new(),
                    source_path: String::new(),
                    favorite: false,
                    order: 0,
                    open_count: 0,
                    last_opened_at: None,
                    created_at: String::new(),
                    updated_at: String::new(),
                    background_color: None,
                    custom_icon: None,
                },
            )
        });
        self.finish_quick_nav_dialog(
            result.map(|r| r.map(|_| ())),
            "app.quick_navigation.item_added",
        );
    }

    pub(super) fn submit_quick_nav_add_group(&mut self) {
        let name = self
            .overlays
            .dialog
            .as_ref()
            .map(|d| d.field_text(0))
            .unwrap_or_default()
            .trim()
            .to_owned();
        let parent = self.quick_nav.group_parent.clone();
        let result = self
            .mutate_quick_nav(|service, model| service.add_group(model, &name, parent.as_deref()));
        if matches!(result, Some(Ok(_))) {
            self.quick_nav.group_parent = None;
        }
        self.finish_quick_nav_dialog(
            result.map(|r| r.map(|_| ())),
            "app.quick_navigation.group_created",
        );
    }

    pub(super) fn submit_quick_nav_edit_item(&mut self, id: &str) {
        let Some(dialog) = self.overlays.dialog.as_ref() else {
            return;
        };
        let name = dialog.field_text(0).trim().to_owned();
        let target = dialog.field_text(1).trim().to_owned();
        let note = dialog.field_text(2).trim().to_owned();
        let background = dialog.field_text(3).trim().to_owned();
        if target.is_empty() {
            if let Some(dialog) = self.overlays.dialog.as_mut() {
                dialog.error = mochi_i18n::text("app.quick_navigation.item_format_required").into();
            }
            return;
        }
        if !background.is_empty() && qn_ui::quick_nav_color(&background).is_none() {
            if let Some(dialog) = self.overlays.dialog.as_mut() {
                dialog.error =
                    mochi_i18n::text("app.quick_navigation.color_format_required").into();
            }
            return;
        }
        let kind = classify_quick_nav_target(&target);
        let result = self.mutate_quick_nav(|service, model| {
            let mut item = model
                .items
                .iter()
                .find(|item| item.id == id)
                .cloned()
                .ok_or_else(|| {
                    anyhow::anyhow!(mochi_i18n::text("app.quick_navigation.item_missing"))
                })?;
            item.name = name;
            item.target = target;
            item.note = note;
            item.background_color = (!background.is_empty()).then_some(background);
            item.kind = kind.into();
            service.upsert_item(model, item)
        });
        self.finish_quick_nav_dialog(
            result.map(|r| r.map(|_| ())),
            "app.quick_navigation.item_updated",
        );
    }

    pub(super) fn submit_quick_nav_rename_group(&mut self, id: &str) {
        let name = self
            .overlays
            .dialog
            .as_ref()
            .map(|d| d.field_text(0))
            .unwrap_or_default()
            .trim()
            .to_owned();
        let result = self.mutate_quick_nav(|service, model| service.rename_group(model, id, &name));
        self.finish_quick_nav_dialog(result, "app.quick_navigation.group_renamed");
    }

    pub(super) fn submit_quick_nav_delete_group(&mut self, id: &str) {
        let result = self.mutate_quick_nav(|service, model| service.delete_group(model, id));
        self.finish_quick_nav_dialog(result, "app.quick_navigation.group_deleted");
    }

    pub(super) fn submit_quick_nav_browser(&mut self) {
        let Some(dialog) = self.overlays.dialog.as_ref() else {
            return;
        };
        let raw_mode = dialog.field_text(0).trim().to_ascii_lowercase();
        let mode = if raw_mode.is_empty() {
            "system"
        } else {
            raw_mode.as_str()
        };
        let path = dialog.field_text(1).trim().to_owned();
        if mode != "system" && mode != "custom" {
            if let Some(dialog) = self.overlays.dialog.as_mut() {
                dialog.error = mochi_i18n::text("app.quick_navigation.browser_mode_invalid").into();
            }
            return;
        }
        if mode == "custom" && path.is_empty() {
            if let Some(dialog) = self.overlays.dialog.as_mut() {
                dialog.error =
                    mochi_i18n::text("app.quick_navigation.custom_browser_path_required").into();
            }
            return;
        }
        let mode_owned = mode.to_owned();
        let result = self.mutate_quick_nav(|service, model| {
            model.settings.browser.mode = mode_owned;
            model.settings.browser.executable_path = path;
            service.save(model)
        });
        self.finish_quick_nav_dialog(result, "app.quick_navigation.browser_settings_saved");
    }

    fn finish_quick_nav_dialog(
        &mut self,
        result: Option<anyhow::Result<()>>,
        status_key: &'static str,
    ) {
        match result {
            Some(Ok(())) => {
                self.close_dialog();
                self.set_local_status(mochi_i18n::text(status_key));
                self.invalidate_main();
            }
            Some(Err(error)) => {
                if let Some(dialog) = self.overlays.dialog.as_mut() {
                    dialog.error = error.to_string();
                }
            }
            None => {}
        }
    }
}

fn classify_quick_nav_target(target: &str) -> &'static str {
    if target.starts_with("http://") || target.starts_with("https://") {
        "web"
    } else if Path::new(target).is_dir() {
        "folder"
    } else if Path::new(target)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("lnk"))
    {
        "application"
    } else {
        "file"
    }
}

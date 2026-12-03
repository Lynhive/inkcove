//! 管理社区资源市场的状态、加载过程、一键安装和页面绘制。
use super::*;
use crate::ui::marketplace::{self as ui, Hit};

#[derive(Default)]
pub(super) struct State {
    pub view: ui::State,
    pub layout: ui::Layout,
    pub workspace_root: Option<PathBuf>,
}

#[allow(clippy::large_enum_variant)]
pub enum Event {
    Catalog(std::result::Result<mochi_core::marketplace::Catalog, String>),
    Installed {
        key: String,
        package: mochi_core::marketplace::Package,
        updated: bool,
        result: std::result::Result<mochi_core::marketplace::InstalledRecord, String>,
    },
}

impl App {
    pub(super) fn open_marketplace(&mut self) {
        if !self.commit_title() || !self.commit_table_cell() {
            return;
        }
        self.open_auxiliary_page(WorkspaceView::Marketplace);
        self.focus = Focus::Main;
        self.refresh_marketplace_installed();
        self.invalidate_main();
        if !self.marketplace.view.loaded && !self.marketplace.view.loading {
            self.refresh_marketplace();
        }
    }

    pub(super) fn refresh_marketplace_installed(&mut self) {
        let current_ws = self.shell.workspace().map(|ws| ws.root.clone());
        self.marketplace.workspace_root = current_ws.clone();
        if let Some(root) = current_ws {
            self.marketplace.view.installed = mochi_core::marketplace::inspect_workspace_status(
                &root,
                &self.marketplace.view.catalog.packages,
            );
        } else {
            self.marketplace.view.installed.clear();
        }
    }

    fn refresh_marketplace(&mut self) {
        if self.marketplace.view.loading || !self.marketplace.view.installing.is_empty() {
            return;
        }
        self.marketplace.view.loading = true;
        self.marketplace.view.error.clear();
        self.file_jobs.submit(PathBuf::new(), self.hwnd_raw, || {
            Ok(crate::file_runtime::Payload::Marketplace(Event::Catalog(
                mochi_core::marketplace::fetch_catalog().map_err(|e| e.to_string()),
            )))
        });
    }

    pub(super) fn finish_marketplace(&mut self, event: Event) {
        match event {
            Event::Catalog(result) => {
                self.marketplace.view.loading = false;
                match result {
                    Ok(catalog) => {
                        let state = &mut self.marketplace.view;
                        state.catalog = catalog;
                        state.loaded = true;
                        state.selected = None;
                        state.page = 0;
                        state.scroll = 0.0;
                        state.focused = None;
                        state.error.clear();
                        state.notice.clear();
                        self.refresh_marketplace_installed();
                    }
                    Err(error) => {
                        self.marketplace.view.error = mochi_i18n::message(
                            "app.marketplace.catalog_load_failed",
                            &[("error", error)],
                        );
                    }
                }
            }
            Event::Installed {
                key,
                package,
                updated,
                result,
            } => {
                self.marketplace.view.installing.remove(&key);
                match result {
                    Ok(record) => {
                        self.marketplace.view.error.clear();
                        self.apply_marketplace_installed_record(&package, &record, updated);
                    }
                    Err(error) => {
                        let msg = mochi_i18n::message(
                            "app.marketplace.install_failed",
                            &[("error", error)],
                        );
                        self.marketplace.view.error = msg.clone();
                        self.show_global_error_in(crate::ui::notifications::Category::System, msg);
                    }
                }
            }
        }
    }

    fn activate_marketplace_plugin_theme(&mut self, theme_key: &str) {
        self.run_plugin_extension_command(&format!("mochi.pluginTheme:{theme_key}"));
        self.persist_chrome_setting(
            "appearance.pluginTheme",
            SettingValue::Text(theme_key.to_owned()),
        );
        self.apply_setting_side_effects("appearance.pluginTheme");
    }

    pub(super) fn apply_marketplace_installed_record(
        &mut self,
        package: &mochi_core::marketplace::Package,
        record: &mochi_core::marketplace::InstalledRecord,
        updated: bool,
    ) {
        let kind = if record.kind.is_empty() {
            package.kind.as_str()
        } else {
            record.kind.as_str()
        };
        match kind {
            "plugin" | "theme" => {
                self.reload_plugins();
                if let Some(ws_root) = self.shell.workspace().map(|ws| ws.root.clone()) {
                    if let Some(installed) = mochi_core::plugins::PluginService::new(&ws_root)
                        .list()
                        .ok()
                        .and_then(|list| list.into_iter().find(|p| p.manifest.id == record.id))
                    {
                        if !installed.manifest.is_code() {
                            if let Some(theme) = installed.manifest.contributes().themes.first() {
                                let theme_key = format!("{}/{}", record.id, theme.id);
                                self.activate_marketplace_plugin_theme(&theme_key);
                            }
                        }
                    }
                }
            }
            "template" => self.reload_templates(),
            "workflow" => {
                self.workflows_sync();
                self.workflows_refresh();
            }
            "desktop-card" => self.desktop_workspace_changed(),
            "agent" | "skill" | "mcp" => {
                self.agent.loaded = false;
            }
            _ => {}
        }
        self.shell.refresh_tree();
        self.refresh_marketplace_installed();
        let notice_key = if updated {
            "app.marketplace.updated_and_enabled"
        } else {
            "app.marketplace.installed_and_enabled"
        };
        let notice = mochi_i18n::message(
            notice_key,
            &[
                ("name", package.title.clone()),
                ("title", package.title.clone()),
            ],
        );
        self.marketplace.view.notice = notice.clone();
        self.show_global_notice(notice);
        self.invalidate_main();
    }

    fn start_marketplace_install(&mut self, index: usize, allow_update: bool) {
        let Some(ws_root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            self.marketplace.view.error =
                mochi_i18n::text("app.marketplace.workspace_required_for_install").into();
            self.invalidate_main();
            return;
        };
        let Some(package) = self.marketplace.view.catalog.packages.get(index).cloned() else {
            return;
        };
        let key = package.key();
        if self.marketplace.view.installing.contains(&key) {
            return;
        }
        self.marketplace.view.installing.insert(key.clone());
        self.marketplace.view.error.clear();
        self.marketplace.view.notice.clear();
        self.invalidate_main();
        self.file_jobs
            .submit(ws_root.clone(), self.hwnd_raw, move || {
                let result =
                    mochi_core::marketplace::download_and_install(&package, &ws_root, allow_update)
                        .map_err(|e| e.to_string());
                Ok(crate::file_runtime::Payload::Marketplace(
                    Event::Installed {
                        key,
                        package,
                        updated: allow_update,
                        result,
                    },
                ))
            });
    }

    fn open_installed_marketplace_package(&mut self, index: usize) {
        let Some(package) = self.marketplace.view.catalog.packages.get(index).cloned() else {
            return;
        };
        let Some(record) = self
            .marketplace
            .view
            .installed
            .get(&package.key())
            .and_then(|s| s.installed_record())
            .cloned()
        else {
            return;
        };
        let kind = if record.kind.is_empty() {
            package.kind.as_str()
        } else {
            record.kind.as_str()
        };
        match kind {
            "plugin" | "theme" => {
                if let Some(ws_root) = self.shell.workspace().map(|ws| ws.root.clone()) {
                    if let Some(plugin) = mochi_core::plugins::PluginService::new(&ws_root)
                        .list()
                        .unwrap_or_default()
                        .into_iter()
                        .find(|p| p.manifest.id == record.id)
                    {
                        if plugin.manifest.is_code() {
                            let trusted = self
                                .plugin_host()
                                .and_then(|host| {
                                    host.with_registry(|r| {
                                        r.plugins.get(&plugin.manifest.id).map(|info| {
                                            !matches!(
                                                info.state,
                                                mochi_plugin_host::PluginState::Untrusted
                                            )
                                        })
                                    })
                                })
                                .unwrap_or(false);
                            if !trusted {
                                self.open_settings("plugins");
                                return;
                            }
                        }
                        if let Some(theme) = plugin.manifest.contributes().themes.first() {
                            let theme_key = format!("{}/{}", plugin.manifest.id, theme.id);
                            self.activate_marketplace_plugin_theme(&theme_key);
                            let msg = mochi_i18n::message(
                                "app.marketplace.installed_and_enabled",
                                &[("name", package.title.clone())],
                            );
                            self.show_global_notice(msg);
                            return;
                        }
                        if !plugin.manifest.contributes().views.is_empty() {
                            if self.open_first_plugin_view(&plugin.manifest.id) {
                                return;
                            }
                            self.open_settings("plugins");
                            return;
                        }
                        if !plugin.manifest.is_code()
                            && plugin.enabled
                            && (plugin.manifest.contributions.navigation
                                || plugin.manifest.contributions.ui.is_some()
                                || !plugin.manifest.contributions.slots.is_empty())
                        {
                            self.plugins.set_workspace(plugin.manifest.id);
                            self.state.view = WorkspaceView::Plugin;
                            self.invalidate_main();
                            return;
                        }
                        self.open_settings("plugins");
                        return;
                    }
                }
                if kind == "plugin" || !record.target_path.exists() {
                    self.open_settings("plugins");
                    return;
                }
                self.open_installed_marketplace_path(&record.target_path);
            }
            "template" => {
                self.reload_templates();
                self.views.templates.selected_group = record.id;
                self.open_auxiliary_page(WorkspaceView::Templates);
            }
            "workflow" => {
                self.workflows_open();
            }
            "desktop-card" => {
                self.open_desktop_manager();
            }
            "agent" | "skill" | "mcp" => {
                self.agent.loaded = false;
                self.agent.section = match kind {
                    "skill" => 1,
                    "mcp" => 2,
                    _ => 0,
                };
                self.state.view = WorkspaceView::AgentConfig;
                self.focus = Focus::Main;
                self.invalidate_main();
            }
            _ => {
                self.open_installed_marketplace_path(&record.target_path);
            }
        }
    }

    fn open_installed_marketplace_path(&mut self, path: &Path) {
        if !path.exists() {
            return;
        }
        if path.is_file() {
            if self.open_file_from_ui(path) {
                self.state.view = WorkspaceView::Editor;
                self.invalidate_main();
            }
        } else if path.is_dir() {
            self.shell.expand(path);
            self.state.view = WorkspaceView::Editor;
            self.invalidate_main();
        }
    }

    pub(super) fn paint_marketplace(&mut self, area: Rect, p: &Palette) {
        if self.marketplace.view.loaded
            && self.shell.workspace().map(|ws| &ws.root) != self.marketplace.workspace_root.as_ref()
        {
            self.refresh_marketplace_installed();
        }
        self.marketplace.view.query_focused = self.focus == Focus::MarketplaceQuery;
        self.marketplace.view.now_ms = Self::now_ms();
        self.marketplace.view.official_packs = self.installed_packs();
        let lay = ui::layout(&self.marketplace.view, area);
        if !lay.query_box.is_empty() {
            let inner_w =
                (lay.query_box.width() - ui::QUERY_TEXT_INSET_LEFT - ui::QUERY_TEXT_INSET_RIGHT)
                    .max(1.0);
            self.marketplace.view.query.sync_singleline_scroll(inner_w);
        }
        self.marketplace.view.scroll = self.marketplace.view.scroll.clamp(0.0, lay.max_scroll);
        ui::paint(&mut self.list, &self.marketplace.view, &lay, p);
        self.marketplace.layout = lay;
    }

    pub(super) fn marketplace_query_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        match self.marketplace.view.query.key(key, shift, ctrl) {
            FieldKey::Cancel => {
                if !self.marketplace.view.query.text().is_empty() {
                    self.marketplace.view.query.clear();
                    self.marketplace.view.page = 0;
                    self.marketplace.view.scroll = 0.0;
                }
                self.focus = Focus::Main;
                self.invalidate_main();
                true
            }
            FieldKey::Submit | FieldKey::Edited => {
                self.marketplace.view.page = 0;
                self.marketplace.view.scroll = 0.0;
                self.invalidate_main();
                true
            }
            FieldKey::Ignored => false,
        }
    }

    pub(super) fn marketplace_query_char(&mut self, ch: char) -> bool {
        if self.marketplace.view.query.char(ch) {
            self.marketplace.view.page = 0;
            self.marketplace.view.scroll = 0.0;
            self.invalidate_main();
            return true;
        }
        false
    }

    pub(super) fn marketplace_click(&mut self, x: f32, y: f32) {
        let hit = self.marketplace.layout.hit(x, y);
        if self.focus == Focus::MarketplaceQuery && hit != Some(Hit::Query) {
            self.focus = Focus::Main;
        }
        if hit == Some(Hit::Query) {
            self.focus = Focus::MarketplaceQuery;
            let text_left = self.marketplace.layout.query_box.left + ui::QUERY_TEXT_INSET_LEFT;
            self.marketplace
                .view
                .query
                .click((x - text_left).max(0.0), false);
            self.marketplace.view.hover = None;
            self.invalidate_main();
            return;
        }
        if let Some(hit) = hit {
            self.marketplace_action(hit);
        }
    }

    fn marketplace_action(&mut self, hit: Hit) {
        match hit {
            Hit::Query => {
                self.focus = Focus::MarketplaceQuery;
            }
            Hit::ClearQuery => {
                self.marketplace.view.query.clear();
                self.marketplace.view.page = 0;
                self.marketplace.view.scroll = 0.0;
            }
            Hit::Refresh => self.refresh_marketplace(),
            Hit::Releases => {
                if !self.marketplace.view.catalog.release.is_empty() {
                    platform::open_external(mochi_core::marketplace::RELEASES_URL);
                }
            }
            Hit::Category(category) => {
                self.marketplace.view.category = category;
                self.marketplace.view.page = 0;
                self.marketplace.view.scroll = 0.0;
            }
            Hit::Previous | Hit::Next => {
                let state = &mut self.marketplace.view;
                state.page = if hit == Hit::Previous {
                    state.page.saturating_sub(1)
                } else {
                    (state.page + 1).min(state.pages() - 1)
                };
                state.scroll = 0.0;
            }
            Hit::Item(i) => {
                self.marketplace.view.selected = Some(i);
                self.marketplace.view.scroll = 0.0;
                self.marketplace.view.focused = None;
            }
            Hit::Back => {
                self.marketplace.view.selected = None;
                self.marketplace.view.scroll = 0.0;
                self.marketplace.view.focused = None;
            }
            Hit::Install(i) => self.start_marketplace_install(i, false),
            Hit::Update(i) => self.start_marketplace_install(i, true),
            Hit::OpenInstalled(i) => self.open_installed_marketplace_package(i),
            Hit::OfficialPackToggle(pack) => {
                if self.installed_packs().is_installed(pack) {
                    self.uninstall_official_pack_action(pack);
                } else {
                    self.install_official_pack_action(pack);
                }
                self.marketplace.view.official_packs = self.installed_packs();
            }
        }
        self.marketplace.view.hover = None;
        self.invalidate_main();
    }

    pub(super) fn marketplace_key(&mut self, key: u16, shift: bool) -> bool {
        if self.state.view != WorkspaceView::Marketplace
            || self.overlays.dialog.is_some()
            || self.overlays.settings_overlay.is_some()
            || self.overlays.menu.is_some()
            || self.overlays.search.is_some()
            || self.overlays.command.is_some()
        {
            return false;
        }
        match key {
            0x1b if self.marketplace.view.selected.is_some() => self.marketplace_action(Hit::Back),
            0x09 => {
                let entries = &self.marketplace.layout.entries;
                if entries.is_empty() {
                    return true;
                }
                let current = entries
                    .iter()
                    .position(|(_, h)| Some(*h) == self.marketplace.view.focused);
                let next = current
                    .map(|i| (i + if shift { entries.len() - 1 } else { 1 }) % entries.len())
                    .unwrap_or(if shift { entries.len() - 1 } else { 0 });
                let (rect, hit) = entries[next];
                self.marketplace.view.focused = Some(hit);
                if matches!(hit, Hit::Item(_)) {
                    let body = self.marketplace.layout.body;
                    if rect.top < body.top {
                        self.marketplace.view.scroll += rect.top - body.top;
                    }
                    if rect.bottom > body.bottom {
                        self.marketplace.view.scroll += rect.bottom - body.bottom;
                    }
                }
            }
            0x0d | 0x20 => {
                if let Some(hit) = self.marketplace.view.focused {
                    self.marketplace_action(hit);
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochi_core::marketplace::{
        build_test_package_archive, install_or_update_archive, Catalog, Category, Package,
        PackageStatus,
    };

    fn test_app_and_workspace() -> (tempfile::TempDir, App, PathBuf) {
        let dir_dir = tempfile::tempdir().unwrap();
        let dir = dir_dir.path().to_path_buf();
        let ws_root = dir.join("ws");
        std::fs::create_dir_all(&ws_root).unwrap();
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            dir.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&ws_root, || {}).unwrap();
        (dir_dir, app, dir)
    }

    fn build_zip_archive(
        dir: &Path,
        asset_name: &str,
        files: &[(&str, &str)],
    ) -> (PathBuf, String, u64) {
        let zip_path = dir.join(asset_name);
        let (sha256, size) = build_test_package_archive(&zip_path, files).unwrap();
        (zip_path, sha256, size)
    }

    #[test]
    fn template_and_theme_archive_install_enables_side_effects_and_opens_target() {
        let (_temp_dir, mut app, base_dir) = test_app_and_workspace();
        let ws_root = app.shell.workspace().unwrap().root.clone();

        // 1. Install a template package archive & apply side effects
        let (tpl_zip, tpl_sha, tpl_size) = build_zip_archive(
            &base_dir,
            "weekly-note-template.zip",
            &[("复盘模板.md", "# 每周复盘\n\n- 本周收获\n")],
        );
        let mut tpl_pkg = Package {
            id: "weekly-note".into(),
            kind: "template".into(),
            category: Category::Template,
            title: "每周复盘模版".into(),
            version: "1.0.0".into(),
            summary: "结构化复盘模版".into(),
            description: String::new(),
            image: None,
            official: true,
            author: "Mochi".into(),
            asset: "weekly-note-template.zip".into(),
            sha256: tpl_sha,
            download_url: String::new(),
            size: tpl_size,
        };

        // Also build a declarative theme plugin archive
        let theme_manifest = serde_json::json!({
            "manifestVersion": 3,
            "id": "nordic-theme",
            "name": "Nordic Theme",
            "version": "1.0.0",
            "contributes": {
                "themes": [
                    {
                        "id": "nordic-light",
                        "label": "Nordic Light",
                        "uiTheme": "light",
                        "colors": { "accent": "#3B82F6" }
                    }
                ]
            }
        })
        .to_string();
        let (theme_zip, theme_sha, theme_size) = build_zip_archive(
            &base_dir,
            "nordic-theme-theme.zip",
            &[("manifest.json", &theme_manifest)],
        );
        let theme_pkg = Package {
            id: "nordic-theme".into(),
            kind: "theme".into(),
            category: Category::Plugin,
            title: "Nordic 主题".into(),
            version: "1.0.0".into(),
            summary: "清爽浅色主题".into(),
            description: String::new(),
            image: None,
            official: true,
            author: "Mochi".into(),
            asset: "nordic-theme-theme.zip".into(),
            sha256: theme_sha,
            download_url: String::new(),
            size: theme_size,
        };

        // And an untrusted code plugin archive to verify trust boundary
        let code_manifest = serde_json::json!({
            "manifestVersion": 3,
            "id": "untrusted-helper",
            "name": "Untrusted Helper",
            "version": "1.0.0",
            "main": "index.js",
            "contributes": {
                "views": [
                    { "id": "main", "slot": "navigation", "title": "Helper" }
                ]
            }
        })
        .to_string();
        let (code_zip, code_sha, code_size) = build_zip_archive(
            &base_dir,
            "untrusted-helper-plugin.zip",
            &[
                ("manifest.json", &code_manifest),
                ("index.js", "exports.activate = function() {};"),
            ],
        );
        let code_pkg = Package {
            id: "untrusted-helper".into(),
            kind: "plugin".into(),
            category: Category::Plugin,
            title: "代码助手插件".into(),
            version: "1.0.0".into(),
            summary: "需信任后运行".into(),
            description: String::new(),
            image: None,
            official: false,
            author: "Community".into(),
            asset: "untrusted-helper-plugin.zip".into(),
            sha256: code_sha,
            download_url: String::new(),
            size: code_size,
        };

        app.marketplace.view.catalog = Catalog {
            release: "v1".into(),
            packages: vec![tpl_pkg.clone(), theme_pkg.clone(), code_pkg.clone()],
        };
        app.marketplace.view.loaded = true;
        app.refresh_marketplace_installed();
        assert_eq!(
            app.marketplace.view.installed.get(&tpl_pkg.key()),
            Some(&PackageStatus::NotInstalled)
        );

        // Install template -> reloads templates & opens Templates view
        let tpl_record = install_or_update_archive(&tpl_pkg, &tpl_zip, &ws_root, false).unwrap();
        app.apply_marketplace_installed_record(&tpl_pkg, &tpl_record, false);
        assert!(matches!(
            app.marketplace.view.installed.get(&tpl_pkg.key()),
            Some(PackageStatus::Installed(_))
        ));
        assert!(app
            .views
            .templates
            .items
            .iter()
            .any(|t| t.name == "复盘模板"));
        app.open_installed_marketplace_package(0);
        assert_eq!(app.state.view, WorkspaceView::Templates);

        // Bump catalog version -> refresh_marketplace_installed detects UpdateAvailable
        tpl_pkg.version = "1.2.0".into();
        app.marketplace.view.catalog.packages[0] = tpl_pkg.clone();
        app.refresh_marketplace_installed();
        assert!(matches!(
            app.marketplace.view.installed.get(&tpl_pkg.key()),
            Some(PackageStatus::UpdateAvailable { latest_version, .. }) if latest_version == "1.2.0"
        ));

        // Install declarative theme -> auto-activates appearance.pluginTheme
        let theme_record =
            install_or_update_archive(&theme_pkg, &theme_zip, &ws_root, false).unwrap();
        app.apply_marketplace_installed_record(&theme_pkg, &theme_record, false);
        assert_eq!(
            app.settings.get("appearance.pluginTheme").as_deref(),
            Some("nordic-theme/nordic-light")
        );

        // Install untrusted code plugin -> OpenInstalled routes to plugins settings, NEVER bypasses trust
        let code_record = install_or_update_archive(&code_pkg, &code_zip, &ws_root, false).unwrap();
        app.apply_marketplace_installed_record(&code_pkg, &code_record, false);
        app.overlays.settings_overlay = None;
        app.open_installed_marketplace_package(2);
        assert_eq!(
            app.overlays
                .settings_overlay
                .as_ref()
                .map(|(tab, _)| tab.as_str()),
            Some("plugins")
        );
    }
}

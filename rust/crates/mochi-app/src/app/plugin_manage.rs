//! 设置 → 插件 → 「管理」菜单：逐项撤销权限、签名信息、回滚、审计日志、私有仓库的安装与更新，
//! 以及 `.mochi-plugin` 包的安装（安装策略来自设置）。
use super::*;
use mochi_core::foundation::work_pool;
use mochi_core::plugins::package::{self, InstallPolicy, Registry, SignatureState};
use mochi_plugin_host::trust;
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver};

/// 首次安装某发布者的签名包时记下它的公钥（之后同名发布者换了公钥会被拒绝）。
const TRUSTED_PUBLISHERS: &str = "app.plugins.trustedPublishers";
const REQUIRE_SIGNATURE: &str = "app.plugins.requireSignature";
const REGISTRIES: &str = "app.plugins.registries";

/// 后台任务的结果，在 `poll_plugin_manage` 中处理。
#[allow(clippy::type_complexity)]
pub(super) enum ManageJob {
    /// 仓库列表加载完成：在 `anchor` 处打开菜单。
    Registries(Rect, std::result::Result<Vec<RegistryOffer>, String>),
    /// 包安装完成：`(名称, 版本, 签名说明, 发布者 → 公钥)`。
    Installed(std::result::Result<(String, String, String, Option<(String, String)>), String>),
}

#[derive(Clone)]
pub(super) struct RegistryOffer {
    label: String,
    source: String,
    id: String,
    version: String,
}

#[derive(Default)]
pub(super) struct ManageState {
    jobs: Vec<Receiver<ManageJob>>,
    offers: Vec<RegistryOffer>,
    pub(super) settings: super::plugin_settings::SettingsLayout,
}

impl App {
    fn install_policy(&self) -> InstallPolicy {
        let trusted_publishers: BTreeMap<String, String> = self
            .settings
            .get(TRUSTED_PUBLISHERS)
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        InstallPolicy {
            trusted_publishers,
            require_signature: self.settings.get(REQUIRE_SIGNATURE).as_deref() == Some("true"),
            allow_downgrade: false,
        }
    }

    fn registry_sources(&self) -> Vec<String> {
        self.settings
            .get(REGISTRIES)
            .unwrap_or_default()
            .lines()
            .flat_map(|line| line.split(','))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// 设置页「导入」按钮：签名包（含旧扩展名）按签名策略安装，其他文件按旧的 zip 格式安装。
    pub(super) fn install_plugin_file(
        &mut self,
        root: &Path,
        path: &Path,
    ) -> std::result::Result<String, String> {
        let is_package = path.extension().is_some_and(|e| {
            e.eq_ignore_ascii_case(package::EXTENSION) || e.eq_ignore_ascii_case("mochi-plugin")
        });
        let service = mochi_core::plugins::PluginService::new(root);
        if !is_package {
            if self.install_policy().require_signature {
                return Err("当前设置只允许安装已签名的 .inkcove-plugin 包".into());
            }
            let plugin = service.install_zip(path).map_err(|e| e.to_string())?;
            return Ok(mochi_i18n::message(
                "common.plugin.imported",
                &[("name", plugin.manifest.name.clone())],
            ));
        }
        let (installed, inspected) = service
            .install_package(path, &self.install_policy())
            .map_err(|e| format!("{e:#}"))?;
        let (label, pin) = signature_label(&inspected.signature);
        if let Some((publisher, key)) = pin {
            self.pin_publisher(&publisher, &key);
        }
        Ok(mochi_i18n::message(
            "app.plugins.package_installed",
            &[
                ("name", installed.manifest.name.clone()),
                ("version", installed.manifest.version.clone()),
                ("signature", label),
            ],
        ))
    }

    fn pin_publisher(&mut self, publisher: &str, key: &str) {
        let mut map = self.install_policy().trusted_publishers;
        if map.get(publisher).map(String::as_str) == Some(key) {
            return;
        }
        map.entry(publisher.to_owned())
            .or_insert_with(|| key.to_owned());
        self.settings.set(
            TRUSTED_PUBLISHERS,
            &serde_json::to_string(&map).unwrap_or_default(),
        );
        let _ = self.settings.flush();
    }

    /// 插件行的「管理」菜单。
    pub(super) fn open_plugin_manage_menu(&mut self, id: &str, anchor: Rect) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let service = mochi_core::plugins::PluginService::new(&root);
        let Some(plugin) = service
            .list()
            .ok()
            .and_then(|list| list.into_iter().find(|p| p.manifest.id == id))
        else {
            return;
        };
        let revoked = trust::revoked_permissions(&self.settings, &root, id);
        let mut items = Vec::new();
        let signature = match service.installed_signature(id) {
            Some(s) => {
                mochi_i18n::message("app.plugins.manage.signed", &[("publisher", s.publisher)])
            }
            None => mochi_i18n::text("app.plugins.manage.unsigned").to_owned(),
        };
        items.push(
            MenuItem::new(
                format!(
                    "{} v{} · {signature}",
                    plugin.manifest.name, plugin.manifest.version
                ),
                MenuAction::PluginManage(id.to_owned(), String::new()),
            )
            .hint(),
        );
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.plugins.manage.permissions"),
                MenuAction::PluginManage(id.to_owned(), String::new()),
            )
            .hint()
            .separated(),
        );
        if plugin.manifest.permissions.is_empty() {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.plugins.manage.no_permissions"),
                    MenuAction::PluginManage(id.to_owned(), String::new()),
                )
                .disabled(true),
            );
        }
        for permission in &plugin.manifest.permissions {
            let wire = permission.wire();
            let scopes = plugin
                .manifest
                .capabilities
                .get(wire)
                .map(|s| format!("（{}）", s.join("、")))
                .unwrap_or_default();
            items.push(
                MenuItem::new(
                    format!("{wire}{scopes}"),
                    MenuAction::PluginManage(id.to_owned(), format!("perm:{wire}")),
                )
                .checked(!revoked.iter().any(|r| r == wire)),
            );
        }
        let backups = service.backups(id).unwrap_or_default();
        items.push(match backups.last() {
            Some((version, _)) => MenuItem::new(
                mochi_i18n::message(
                    "app.plugins.manage.rollback",
                    &[("version", version.clone())],
                ),
                MenuAction::PluginManage(id.to_owned(), "rollback".into()),
            )
            .separated(),
            None => MenuItem::new(
                mochi_i18n::text("app.plugins.manage.no_backup"),
                MenuAction::PluginManage(id.to_owned(), String::new()),
            )
            .disabled(true)
            .separated(),
        });
        let audit = mochi_plugin_host::storage::data_dir(&root, id).join("audit.jsonl");
        items.push(if audit.is_file() {
            MenuItem::new(
                mochi_i18n::text("app.plugins.manage.audit"),
                MenuAction::PluginManage(id.to_owned(), "audit".into()),
            )
        } else {
            MenuItem::new(
                mochi_i18n::text("app.plugins.manage.no_audit"),
                MenuAction::PluginManage(id.to_owned(), String::new()),
            )
            .disabled(true)
        });
        items.push(MenuItem::new(
            mochi_i18n::text("app.plugins.manage.registries"),
            MenuAction::PluginManage(String::new(), format!("registries:{}", rect_key(anchor))),
        ));
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.plugins.remove"),
                MenuAction::PluginManage(id.to_owned(), "settings:uninstall".into()),
            )
            .danger()
            .separated(),
        );
        self.overlays.menu = Some(Menu::open_anchored(items, anchor, self.renderer.viewport()));
    }

    pub(super) fn run_plugin_manage(&mut self, id: &str, action: &str) {
        if let Some(action) = action.strip_prefix("settings:") {
            self.run_plugin_settings_action(id, action);
            return;
        }
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let service = mochi_core::plugins::PluginService::new(&root);
        let name = service
            .list()
            .ok()
            .and_then(|l| l.into_iter().find(|p| p.manifest.id == id))
            .map(|p| p.manifest.name)
            .unwrap_or_else(|| id.to_owned());
        if let Some(permission) = action.strip_prefix("perm:") {
            let mut revoked = trust::revoked_permissions(&self.settings, &root, id);
            let key = if let Some(i) = revoked.iter().position(|r| r == permission) {
                revoked.remove(i);
                "app.plugins.restored"
            } else {
                revoked.push(permission.to_owned());
                "app.plugins.revoked"
            };
            trust::set_revoked_permissions(&self.settings, &root, id, &revoked);
            if let Some(host) = self.plugin_host() {
                host.set_revoked_permissions(id, revoked);
            }
            self.plugins_slots_dirty();
            self.show_global_notice_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    key,
                    &[("name", name), ("permission", permission.to_owned())],
                ),
            );
        } else if action == "rollback" {
            match service.rollback(id) {
                Ok(manifest) => {
                    self.reload_plugins();
                    self.show_global_notice_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::message(
                            "app.plugins.rolled_back",
                            &[("name", manifest.name), ("version", manifest.version)],
                        ),
                    );
                }
                Err(error) => self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    format!("{error:#}"),
                ),
            }
        } else if action == "audit" {
            let audit = mochi_plugin_host::storage::data_dir(&root, id).join("audit.jsonl");
            self.close_settings();
            self.open_file_from_ui(&audit);
        } else if let Some(anchor) = action.strip_prefix("registries:") {
            self.load_registry_offers(parse_rect_key(anchor));
        } else if let Some(index) = action.strip_prefix("offer:") {
            if let Some(offer) = index
                .parse::<usize>()
                .ok()
                .and_then(|i| self.plugins.manage.offers.get(i).cloned())
            {
                self.install_registry_offer(&root, offer);
            }
        }
    }

    fn load_registry_offers(&mut self, anchor: Rect) {
        let sources = self.registry_sources();
        if sources.is_empty() {
            self.show_global_notice_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::text("app.plugins.registry_none"),
            );
            return;
        }
        let installed = self
            .shell
            .workspace()
            .and_then(|ws| {
                mochi_core::plugins::PluginService::new(&ws.root)
                    .list()
                    .ok()
            })
            .unwrap_or_default();
        let (tx, rx) = channel();
        self.plugins.manage.jobs.push(rx);
        let hwnd = self.hwnd_raw;
        work_pool::background()
            .spawn(move || {
                let result = (|| {
                    let registries: Vec<Registry> = sources
                        .iter()
                        .map(|s| Registry::load(s).map_err(|e| format!("{s}：{e:#}")))
                        .collect::<std::result::Result<_, _>>()?;
                    let mut offers = Vec::new();
                    for (plugin, entry, registry) in
                        package::available_updates(&installed, &registries)
                    {
                        offers.push(RegistryOffer {
                            label: mochi_i18n::message(
                                "app.plugins.registry_update",
                                &[
                                    ("name", plugin.manifest.name.clone()),
                                    ("version", entry.version.clone()),
                                ],
                            ),
                            source: registry.source.clone(),
                            id: entry.id.clone(),
                            version: entry.version.clone(),
                        });
                    }
                    for registry in &registries {
                        for entry in registry.latest() {
                            if installed.iter().any(|p| p.manifest.id == entry.id) {
                                continue;
                            }
                            offers.push(RegistryOffer {
                                label: mochi_i18n::message(
                                    "app.plugins.registry_install",
                                    &[
                                        ("name", entry.name.clone()),
                                        ("version", entry.version.clone()),
                                        (
                                            "registry",
                                            if registry.index.name.is_empty() {
                                                registry.source.clone()
                                            } else {
                                                registry.index.name.clone()
                                            },
                                        ),
                                    ],
                                ),
                                source: registry.source.clone(),
                                id: entry.id.clone(),
                                version: entry.version.clone(),
                            });
                        }
                    }
                    Ok(offers)
                })();
                let _ = tx.send(ManageJob::Registries(anchor, result));
                wake(hwnd);
            })
            .expect("submit worker task");
    }

    fn install_registry_offer(&mut self, root: &Path, offer: RegistryOffer) {
        let mut policy = self.install_policy();
        let root = root.to_path_buf();
        let (tx, rx) = channel();
        self.plugins.manage.jobs.push(rx);
        let hwnd = self.hwnd_raw;
        work_pool::background()
            .spawn(move || {
                let result = (|| {
                    let registry = Registry::load(&offer.source).map_err(|e| format!("{e:#}"))?;
                    let entry = registry
                        .index
                        .plugins
                        .iter()
                        .find(|e| e.id == offer.id && e.version == offer.version)
                        .ok_or("仓库中已没有这个版本")?
                        .clone();
                    // 仓库条目声明的发布者公钥视为受信（仓库地址是用户自己配置的）。
                    if !entry.publisher.is_empty() && !entry.public_key.is_empty() {
                        policy
                            .trusted_publishers
                            .entry(entry.publisher.clone())
                            .or_insert_with(|| entry.public_key.clone());
                    }
                    let temp = std::env::temp_dir().join("mochi-plugin-downloads");
                    let file = registry
                        .fetch(&entry, &temp)
                        .map_err(|e| format!("{e:#}"))?;
                    let service = mochi_core::plugins::PluginService::new(&root);
                    let outcome = service.install_package(&file, &policy);
                    let _ = std::fs::remove_file(&file);
                    let (installed, inspected) = outcome.map_err(|e| format!("{e:#}"))?;
                    let (label, pin) = signature_label(&inspected.signature);
                    Ok((
                        installed.manifest.name,
                        installed.manifest.version,
                        label,
                        pin,
                    ))
                })();
                let _ = tx.send(ManageJob::Installed(result));
                wake(hwnd);
            })
            .expect("submit worker task");
    }

    /// 每帧调用：处理仓库加载与安装结果。
    pub(super) fn poll_plugin_manage(&mut self) -> bool {
        let mut done = Vec::new();
        self.plugins.manage.jobs.retain(|rx| match rx.try_recv() {
            Ok(job) => {
                done.push(job);
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(_) => false,
        });
        let handled = !done.is_empty();
        for job in done {
            match job {
                ManageJob::Registries(_, Err(error)) | ManageJob::Installed(Err(error)) => self
                    .show_global_error_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::message("app.plugins.registry_failed", &[("error", error)]),
                    ),
                ManageJob::Registries(_, Ok(offers)) if offers.is_empty() => self
                    .show_global_notice_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::text("app.plugins.registry_empty"),
                    ),
                ManageJob::Registries(anchor, Ok(offers)) => {
                    let items = offers
                        .iter()
                        .enumerate()
                        .map(|(i, o)| {
                            MenuItem::new(
                                &o.label,
                                MenuAction::PluginManage(String::new(), format!("offer:{i}")),
                            )
                        })
                        .collect();
                    self.plugins.manage.offers = offers;
                    self.overlays.menu =
                        Some(Menu::open_anchored(items, anchor, self.renderer.viewport()));
                    self.invalidate_main();
                }
                ManageJob::Installed(Ok((name, version, signature, pin))) => {
                    if let Some((publisher, key)) = pin {
                        self.pin_publisher(&publisher, &key);
                    }
                    self.reload_plugins();
                    self.show_global_notice_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::message(
                            "app.plugins.package_installed",
                            &[
                                ("name", name),
                                ("version", version),
                                ("signature", signature),
                            ],
                        ),
                    );
                }
            }
        }
        handled
    }

    /// 未信任插件的状态文字：更新后新增了权限时列出来，让用户知道这次信任意味着什么。
    pub(super) fn plugin_untrusted_label(&self, id: &str) -> Option<String> {
        let host = self.plugin_host()?;
        let permissions = host.with_registry(|r| {
            r.plugins.get(id).map(|p| {
                p.manifest
                    .permissions
                    .iter()
                    .map(|perm| perm.wire().to_owned())
                    .collect::<Vec<_>>()
            })
        })?;
        let added = trust::permission_changes(&self.settings, host.root(), id, &permissions);
        (!added.is_empty()).then(|| {
            mochi_i18n::message(
                "app.plugins.manage.new_permissions",
                &[("permissions", added.join("、"))],
            )
        })
    }
}

fn signature_label(state: &SignatureState) -> (String, Option<(String, String)>) {
    match state {
        SignatureState::Unsigned => (
            mochi_i18n::text("app.plugins.manage.unsigned").to_owned(),
            None,
        ),
        SignatureState::Signed {
            publisher,
            public_key,
            ..
        } => (
            mochi_i18n::message(
                "app.plugins.manage.signed",
                &[("publisher", publisher.clone())],
            ),
            Some((publisher.clone(), public_key.clone())),
        ),
    }
}

fn rect_key(r: Rect) -> String {
    format!("{},{},{},{}", r.left, r.top, r.right, r.bottom)
}

fn parse_rect_key(s: &str) -> Rect {
    let v: Vec<f32> = s.split(',').filter_map(|n| n.parse().ok()).collect();
    match v.as_slice() {
        [l, t, r, b] => Rect::new(*l, *t, *r, *b),
        _ => Rect::new(0.0, 0.0, 0.0, 0.0),
    }
}

fn wake(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
            Some(windows::Win32::Foundation::HWND(hwnd as *mut _)),
            platform::WM_APP_PLUGINS,
            windows::Win32::Foundation::WPARAM(0),
            windows::Win32::Foundation::LPARAM(0),
        );
    }
}

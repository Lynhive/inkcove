//! 管理控制台后台任务、执行结果和关闭前的收尾检查。
use super::*;
use mochi_core::foundation::work_pool;
type JobResult = std::result::Result<Value, String>;
#[cfg(test)]
#[test]
fn background_jobs_prevent_close_until_their_result_is_collected() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    app.console_jobs.jobs.insert(
        "test".into(),
        Job {
            root,
            kind: "workspace_transfer".into(),
            rx,
            result: None,
        },
    );
    assert!(!app.console_jobs_ready_for_close());
    tx.send(Ok(json!({"done":true}))).unwrap();
    assert!(app.console_jobs_ready_for_close());
    assert!(app.console_jobs.jobs["test"].result.is_some());
}
struct Job {
    root: PathBuf,
    kind: String,
    rx: Receiver<JobResult>,
    result: Option<JobResult>,
}
#[derive(Default)]
pub(in crate::app) struct SystemState {
    jobs: HashMap<String, Job>,
    pub(super) reviewing: bool,
}
impl App {
    pub(in crate::app) fn console_poll_jobs(&mut self) {
        let mut finished = Vec::new();
        let mut reload_plugins = false;
        for (id, job) in &mut self.console_jobs.jobs {
            if job.result.is_none() {
                match job.rx.try_recv() {
                    Ok(r) => job.result = Some(r),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        job.result = Some(Err("后台任务已中断".into()))
                    }
                    Err(_) => {}
                }
                if job.result.is_some() {
                    finished.push((id.clone(), job.kind.clone()));
                }
                // 后台安装插件完成：运行中的插件宿主立即发现新插件（仍需信任才运行）。
                if job.kind == "plugins_manage" && matches!(job.result, Some(Ok(_))) {
                    reload_plugins = true;
                }
            }
        }
        for (id, kind) in finished {
            let _ = self.console_job_status(&kind, &id);
        }
        if reload_plugins {
            self.reload_plugins();
        }
        // 任务运行期间，用户可能切换对话。等该对话再次成为当前对话时，
        // 要根据已保存的执行回执恢复状态。
        let pending: Vec<_> = self
            .ai
            .panel
            .active
            .as_ref()
            .into_iter()
            .flat_map(|c| &c.messages)
            .filter_map(|m| m.get("pendingConsoleAction"))
            .filter(|v| v["status"] == "running")
            .filter_map(|v| v["result"]["jobId"].as_str().map(str::to_owned))
            .collect();
        for id in pending {
            let result = match self.console_jobs.jobs.get(&id) {
                Some(job) if job.result.is_none() => continue,
                Some(job) => match job.result.as_ref().unwrap() {
                    Ok(value) => json!({"jobId":id,"status":"completed","result":value}),
                    Err(error) => json!({"jobId":id,"status":"failed","error":error}),
                },
                None => {
                    json!({"jobId":id,"status":"failed","error":"运行记录已不可用，请先检查实际状态再决定是否重试"})
                }
            };
            self.console_update_job_receipts(&id, &result);
        }
    }
    pub(in crate::app) fn console_jobs_ready_for_close(&mut self) -> bool {
        self.console_poll_jobs();
        if self
            .console_jobs
            .jobs
            .values()
            .any(|job| job.result.is_none())
        {
            self.show_global_notice_in(
                crate::ui::notifications::Category::System,
                "控制台后台任务仍在运行，请等待完成后再关闭应用",
            );
            return false;
        }
        true
    }
    fn console_job(
        &mut self,
        kind: &str,
        f: impl FnOnce() -> CResult<Value> + Send + 'static,
    ) -> CResult<Value> {
        self.console_poll_jobs();
        ensure!(
            self.console_jobs.jobs.values().all(|j| j.result.is_some()),
            "已有控制台后台任务运行中，请先查询其状态再继续"
        );
        ensure!(
            self.console_jobs.jobs.len() < 128,
            "后台任务记录已满，请重启应用后继续"
        );
        let root = self.console_root()?;
        let id = mochi_core::paths::random_base36(16);
        let (tx, rx) = std::sync::mpsc::channel();
        let hwnd_raw = self.hwnd_raw;
        work_pool::background().spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
                .map_err(|_| "后台操作异常退出".to_owned())
                .and_then(|r| r.map_err(|e| format!("{e:#}")));
            let _ = tx.send(result);
            if hwnd_raw != 0 {
                // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        platform::WM_APP_FILES_CHANGED,
                        windows::Win32::Foundation::WPARAM(0),
                        windows::Win32::Foundation::LPARAM(0),
                    );
                }
            }
        })?;
        self.console_jobs.jobs.insert(
            id.clone(),
            Job {
                root,
                kind: kind.into(),
                rx,
                result: None,
            },
        );
        Ok(json!({"jobId":id,"status":"running","pollAfterMs":1000}))
    }
    fn console_job_status(&mut self, kind: &str, id: &str) -> CResult<Value> {
        let root = self.console_root()?;
        let job = self
            .console_jobs
            .jobs
            .get_mut(id)
            .context("后台任务不存在")?;
        ensure!(
            job.root == root && job.kind == kind,
            "后台任务不属于当前工作区或工具"
        );
        if job.result.is_none() {
            match job.rx.try_recv() {
                Ok(r) => job.result = Some(r),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => job.result = Some(Err("后台任务已中断".into())),
            }
        }
        let result = match &job.result {
            None => json!({"jobId":id,"status":"running","pollAfterMs":1000}),
            Some(Ok(v)) => json!({"jobId":id,"status":"completed","result":v}),
            Some(Err(e)) => json!({"jobId":id,"status":"failed","error":e}),
        };
        if result["status"] == "completed" {
            self.shell.refresh_tree();
            self.home_dirty = true;
        }
        self.console_update_job_receipts(id, &result);
        Ok(result)
    }
    // 传输操作可以明确指定工作区外的路径，但仍须遵守
    // 与工作区内操作相同的动作和目录策略。
    pub(super) fn console_external(&self, path: &str, write: bool) -> CResult<PathBuf> {
        use mochi_core::ai::permission::AiToolAction;
        let p = PathBuf::from(path);
        ensure!(p.is_absolute(), "需要绝对路径");
        let p = if p.exists() {
            p.canonicalize()?
        } else {
            p.parent()
                .context("缺少父目录")?
                .canonicalize()?
                .join(p.file_name().context("缺少文件名")?)
        };
        let perms = self.ai.permissions.as_ref().context("权限服务不可用")?;
        let normalized = mochi_core::paths::forward_slash_path(&p);
        let s = if let Some(rest) = normalized.strip_prefix("//?/UNC/") {
            format!("//{rest}")
        } else {
            normalized
                .strip_prefix("//?/")
                .unwrap_or(&normalized)
                .to_owned()
        };
        perms
            .assert_tool_action_allowed(
                if write {
                    AiToolAction::WriteFile
                } else {
                    AiToolAction::ReadFile
                },
                Some(&s),
            )
            .map_err(|e| anyhow::anyhow!(e.message))?;
        if write && perms.path_requires_proposal(&s) && !self.console_automatic() {
            return Err(ApprovalRequired.into());
        }
        Ok(p)
    }
    pub(super) fn console_system(
        &mut self,
        hwnd: HWND,
        name: &str,
        action: &str,
        a: &Value,
    ) -> CResult<Value> {
        let root = self.console_root()?;
        let d = data(a);
        if action == "status" && a["id"].is_string() {
            return self.console_job_status(name, text(a, "id")?);
        }
        match name {
            "plugins_manage" if self.console_plugin_runtime_action(action) => {
                self.console_plugin_runtime(action, a)
            }
            "plugins_manage" if matches!(action, "scaffold" | "validate" | "doctor" | "migrate" | "test") => {
                self.console_plugin_authoring(name, action, a)
            }
            "plugins_manage" => {
                let svc = mochi_core::plugins::PluginService::new(&root);
                self.console_scope(&svc.root().to_string_lossy(), action != "list")?;
                if action == "list" {
                    return Ok(json!(svc.list()?.iter().map(|p|json!({"manifest":p.manifest,"path":p.directory,"enabled":p.enabled})).collect::<Vec<_>>()));
                }
                if matches!(action, "enable" | "disable" | "uninstall") {
                    let id = text(a, "id")?;
                    ensure!(
                        svc.list()?.iter().any(|p| p.manifest.id == id),
                        "插件不存在"
                    );
                    if action == "uninstall" {
                        svc.uninstall(id)?;
                        self.revoke_plugin_trust(id);
                    } else {
                        svc.set_enabled(id, action == "enable")?;
                    }
                    // 运行中的宿主立即停用 / 重新加载，不必等重启。
                    self.reload_plugins();
                    return Ok(json!({"applied":true}));
                }
                let path = self.console_target(a, false)?;
                if action == "install" {
                    return self.console_job(name, move || {
                        mochi_core::console_system::install_plugin(&root, &path)
                    });
                }
                ensure!(action == "package", "未知插件操作");
                let dest = self.console_external(text(d, "destination")?, true)?;
                ensure!(!dest.exists(), "目标已存在");
                ensure!(
                    !dest.starts_with(path.canonicalize()?),
                    "打包目标不能位于插件目录内"
                );
                self.console_job(name, move || {
                    svc.package_dir(path, &dest)?;
                    Ok(json!({"path":dest}))
                })
            }
            "mapped_folders_manage" => {
                let svc = mochi_core::mapped_folders::Service::new(&root);
                self.console_path(
                    &mochi_core::paths::mapped_folders_file(&root).to_string_lossy(),
                    action != "list",
                )?;
                let mut config = svc.load()?;
                if action == "list" {
                    return Ok(versioned(json!(config)));
                }
                check_revision(a, &json!(config))?;
                match action {
                    "add" => {
                        let lib = self.console_path(text(d, "libraryPath")?, false)?;
                        ensure!(lib.is_dir(), "知识库不存在");
                        let parent = if let Some(p) = d["parentPath"].as_str() {
                            self.console_path(p, false)?
                        } else {
                            lib.clone()
                        };
                        let source = self.console_external(text(d, "source")?, false)?;
                        let rules = d
                            .get("rules")
                            .cloned()
                            .map(serde_json::from_value)
                            .transpose()?
                            .unwrap_or_default();
                        svc.add_at(&lib, &parent, &source, text(d, "name")?, rules)?;
                    }
                    "delete" => {
                        let id = text(a, "id")?;
                        ensure!(config.folders.iter().any(|f| f.id == id), "映射不存在");
                        config.folders.retain(|f| f.id != id);
                        svc.save(&config)?;
                    }
                    "update" => {
                        let id = text(a, "id")?;
                        let f = config
                            .folders
                            .iter_mut()
                            .find(|f| f.id == id)
                            .context("映射不存在")?;
                        if let Some(n) = d["name"].as_str() {
                            ensure!(
                                !n.trim().is_empty() && !n.contains(['/', '\\', '\0']),
                                "名称无效"
                            );
                            f.name = n.trim().into();
                        }
                        if let Some(r) = d.get("rules") {
                            f.rules = serde_json::from_value(r.clone())?;
                        }
                        if let Some(s) = d["source"].as_str() {
                            let p = self.console_external(s, false)?;
                            ensure!(
                                p.is_dir() && !f.parent().canonicalize()?.starts_with(&p),
                                "映射来源无效"
                            );
                            f.source = p.to_string_lossy().into_owned();
                        }
                        for (i, f) in config.folders.iter().enumerate() {
                            ensure!(
                                !config.folders[..i].iter().any(|o| o.library_path
                                    == f.library_path
                                    && (o.source == f.source
                                        || (o.parent() == f.parent()
                                            && o.name.eq_ignore_ascii_case(&f.name)))),
                                "映射名称或来源重复"
                            );
                        }
                        svc.save(&config)?;
                    }
                    _ => bail!("未知映射操作"),
                }
                self.shell.refresh_tree();
                Ok(versioned(json!(svc.load()?)))
            }
            "workspace_transfer" => match action {
                "inspect" => {
                    let p = self.console_external(text(a, "path")?, false)?;
                    self.console_job(name, move || {
                        mochi_core::console_system::inspect_archive(&p)
                    })
                }
                "export" => {
                    ensure!(
                        !self.shell.tabs().iter().any(|t| t.dirty()),
                        "请先保存文档后导出"
                    );
                    self.console_scope(&root.to_string_lossy(), false)?;
                    let p = self.console_external(text(a, "path")?, true)?;
                    self.console_job(name, move || {
                        mochi_core::console_system::export_workspace(&root, &p)
                    })
                }
                "import" => {
                    let p = self.console_external(text(a, "path")?, false)?;
                    let dest = self.console_external(text(d, "destination")?, true)?;
                    self.console_job(name, move || {
                        mochi_core::console_system::import_workspace(&p, &dest)
                    })
                }
                _ => bail!("未知工作区传输操作"),
            },
            "sync_manage" => {
                self.console_scope(&root.to_string_lossy(), action != "status")?;
                ensure!(
                    !matches!(action, "pull" | "resolve")
                        || !self.shell.tabs().iter().any(|t| t.dirty()),
                    "请先保存已打开文档后同步"
                );
                if action == "resolve" {
                    self.console_path(text(d, "path")?, true)?;
                }
                let action = action.to_owned();
                let d = d.clone();
                self.console_job(name, move || {
                    mochi_core::console_system::sync(&root, &action, &d)
                })
            }
            "marketplace_manage" => {
                // 每次安装都使用经过身份验证的最新目录；绝不接受模型输出中的网址或哈希值。
                if action == "install" {
                    self.console_scope(&root.to_string_lossy(), true)?;
                }
                let id = a["id"].as_str().map(str::to_owned);
                let install = action == "install";
                ensure!(
                    matches!(action, "list" | "refresh" | "install"),
                    "未知市场操作"
                );
                self.console_job(name, move || {
                    let c = mochi_core::marketplace::fetch_catalog()?;
                    if !install {
                        return Ok(json!({"release":c.release,"packages":c.packages}));
                    }
                    let p = c
                        .packages
                        .iter()
                        .find(|p| Some(p.id.as_str()) == id.as_deref())
                        .context("市场条目不存在")?;
                    let temp = std::env::temp_dir().join(format!(
                        "mochi-market-{}.zip",
                        mochi_core::paths::random_base36(16)
                    ));
                    let r = (|| {
                        mochi_core::marketplace::download(p, &temp)?;
                        let path = mochi_core::marketplace::install_archive(p, &temp, &root)?;
                        Ok(json!({"installed":true,"path":path,"package":p}))
                    })();
                    let _ = std::fs::remove_file(temp);
                    r
                })
            }
            "updates_manage" => match action {
                "check" if mochi_core::distribution::is_store() => {
                    self.console_job(name, move || {
                        let update = platform::store::check_update().map_err(anyhow::Error::msg)?;
                        Ok(json!({"channel":"microsoft-store","available":update.is_some(),"url":mochi_core::distribution::STORE_URI}))
                    })
                }
                "download" | "install" if mochi_core::distribution::is_store() => {
                    ensure!(platform::store::open_store(), "无法打开 Microsoft Store");
                    Ok(json!({"channel":"microsoft-store","openedStore":true,"installerStarted":false}))
                }
                "get" => Ok(
                    json!({"currentVersion":env!("CARGO_PKG_VERSION"),"available":self.updates.update_available.as_ref().map(|u|json!({"version":u.latest_version,"notes":u.notes})),"checking":self.updates.update_rx.is_some(),"downloading":self.updates.update_download_rx.is_some()}),
                ),
                "check" | "download" => {
                    let download = action == "download";
                    self.console_job(name,move||{let update=mochi_core::updates::check_latest_release(env!("CARGO_PKG_VERSION")).map_err(anyhow::Error::msg)?;let Some(u)=update else{return Ok(json!({"available":false}));};if download{let path=mochi_core::updates::download_installer(&u).map_err(anyhow::Error::msg)?;let fingerprint=mochi_core::console_system::fingerprint(&path)?;Ok(json!({"available":true,"version":u.latest_version,"path":path,"fingerprint":fingerprint}))}else{Ok(json!({"available":true,"version":u.latest_version,"notes":u.notes,"url":u.url}))}})
                }
                "install" => {
                    let result = self.console_job_status(name, text(a, "id")?)?;
                    ensure!(result["status"] == "completed", "下载尚未完成");
                    let p = PathBuf::from(text(&result["result"], "path")?);
                    ensure!(
                        mochi_core::console_system::fingerprint(&p)?
                            == text(&result["result"], "fingerprint")?,
                        "安装包下载后发生变化，请重新下载"
                    );
                    ensure!(self.prepare_close(), "当前内容保存失败，不能安装更新");
                    ensure!(!hwnd.is_invalid(), "应用窗口不可用");
                    launch_installer_after_exit(&p).map_err(anyhow::Error::msg)?;
                    self.desktop.exit_requested = true;
                    // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
                    unsafe {
                        windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            Some(hwnd),
                            windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                            windows::Win32::Foundation::WPARAM(0),
                            windows::Win32::Foundation::LPARAM(0),
                        )?;
                    }
                    Ok(json!({"installerStarted":true,"exiting":true}))
                }
                _ => bail!("未知更新操作"),
            },
            _ => bail!("未知控制台工具：{name}"),
        }
    }
}

impl App {
    /// AI 插件创作：生成工程、校验、体检、迁移与测试。工程目录是工作区外的绝对路径（或工作区内的开发文件夹）。
    fn console_plugin_authoring(&mut self, name: &str, action: &str, a: &Value) -> CResult<Value> {
        use mochi_core::ai::permission::AiToolAction;
        let d = data(a);
        let write = match action {
            "scaffold" => true,
            "migrate" => d["write"].as_bool().unwrap_or(false),
            _ => false,
        };
        let path = self.console_external(text(d, "path")?, write)?;
        match action {
            "scaffold" => {
                let template = d["template"].as_str().unwrap_or("basic");
                let folder = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "plugin".into());
                let id = d["id"].as_str().map(str::to_owned).unwrap_or_else(|| {
                    format!(
                        "local.{}",
                        folder
                            .to_ascii_lowercase()
                            .chars()
                            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                            .collect::<String>()
                    )
                });
                let title = d["name"].as_str().unwrap_or(&folder).to_owned();
                let files = mochi_plugin_host::devtools::scaffold(&path, template, &id, &title)?;
                Ok(json!({ "created": files, "id": id, "template": template,
                    "templates": mochi_plugin_host::devtools::TEMPLATES.iter().map(|(t, d)| json!({"id": t, "description": d})).collect::<Vec<_>>() }))
            }
            "validate" => {
                let manifest = mochi_core::plugins::read_manifest_dir(&path)?;
                mochi_core::plugins::validate(&manifest)?;
                Ok(json!({ "valid": true, "id": manifest.id, "version": manifest.version }))
            }
            "doctor" => Ok(json!({ "findings": mochi_plugin_host::devtools::doctor(&path) })),
            "migrate" => {
                let changes = mochi_plugin_host::devtools::migrate(&path, write)?;
                Ok(json!({
                    "written": write,
                    "changes": changes.iter().map(|(file, count)| json!({"file": file, "replacements": count})).collect::<Vec<_>>(),
                }))
            }
            _ => {
                // 测试会运行插件代码，等同于执行程序。
                self.ai
                    .permissions
                    .as_ref()
                    .context("权限服务不可用")?
                    .assert_tool_action_allowed(AiToolAction::ExecuteCommand, None)
                    .map_err(|e| anyhow::anyhow!(e.message))?;
                self.console_job(name, move || {
                    Ok(json!(mochi_plugin_host::devtools::run_tests(&path)?))
                })
            }
        }
    }

    fn console_plugin_runtime_action(&self, action: &str) -> bool {
        matches!(
            action,
            "runtime" | "logs" | "reload" | "trust" | "develop" | "config" | "run"
        )
    }

    /// 插件运行时操作。运行插件代码等同于执行程序：信任与开发者目录需要“执行命令”权限。
    fn console_plugin_runtime(&mut self, action: &str, a: &Value) -> CResult<Value> {
        use mochi_core::ai::permission::AiToolAction;
        let d = data(a);
        let require_execute = |app: &Self| -> CResult<()> {
            app.ai
                .permissions
                .as_ref()
                .context("权限服务不可用")?
                .assert_tool_action_allowed(AiToolAction::ExecuteCommand, None)
                .map_err(|e| anyhow::anyhow!(e.message))
        };
        if action == "develop" {
            require_execute(self)?;
            let path = self.console_external(text(d, "path")?, false)?;
            ensure!(
                path.join("manifest.json").is_file(),
                "目录中没有 manifest.json"
            );
            let mut paths = mochi_plugin_host::trust::development_paths(&self.settings);
            paths.retain(|p| p != &path);
            let enabled = d["enabled"].as_bool().unwrap_or(true);
            if enabled {
                paths.push(path.clone());
            }
            mochi_plugin_host::trust::set_development_paths(&self.settings, &paths);
            let _ = self.settings.flush();
            self.ensure_plugin_host();
            return Ok(json!({"applied": true, "developmentPaths": paths}));
        }
        let host = self
            .plugin_host()
            .cloned()
            .context("插件宿主未运行（需要先打开工作区）")?;
        match action {
            "runtime" => Ok(host.with_registry(|r| {
                json!({
                    "plugins": r.plugins.values().collect::<Vec<_>>(),
                    "commands": r.commands,
                    "views": r.views.iter().map(|v| json!({
                        "plugin": v.plugin, "id": v.contribution.id, "slot": v.contribution.slot,
                        "title": v.contribution.title, "rendered": v.tree.is_some(),
                    })).collect::<Vec<_>>(),
                    "statusItems": r.status,
                    "interceptors": r.interceptors,
                    "subscriptions": r.subscriptions,
                    "aiTools": r.ai_tools,
                    "developmentPaths": mochi_plugin_host::trust::development_paths(&self.settings),
                })
            })),
            "logs" => Ok(json!(host.logs(text(a, "id")?))),
            "reload" => {
                match a["id"].as_str() {
                    Some(id) => host.reload(id).map_err(anyhow::Error::msg)?,
                    None => host.reload_all(),
                }
                self.plugins_slots_dirty();
                Ok(json!({"applied": true}))
            }
            "trust" => {
                require_execute(self)?;
                let id = text(a, "id")?;
                ensure!(
                    host.with_registry(|r| r.plugins.contains_key(id)),
                    "插件不存在"
                );
                self.trust_plugin(id);
                Ok(json!({"applied": true}))
            }
            "config" => {
                let id = text(a, "id")?;
                if let Some(key) = d["key"].as_str() {
                    host.set_config(id, key, d["value"].clone())
                        .map_err(anyhow::Error::msg)?;
                }
                Ok(json!(host.config(id).map_err(anyhow::Error::msg)?))
            }
            "run" => {
                let command = text(d, "command")?;
                let args = match d.get("args").cloned() {
                    Some(Value::Array(items)) => items,
                    Some(Value::Null) | None => Vec::new(),
                    Some(other) => vec![other],
                };
                // 控制台在界面线程上执行；插件命令可能反过来调用需要界面线程的工具，
                // 因此异步执行，结果通过 logs 查看。
                host.execute_command(command, args, "ai")
                    .map_err(anyhow::Error::msg)?;
                Ok(json!({"started": true, "hint": "命令在后台执行；稍后用 logs 查看插件输出"}))
            }
            _ => anyhow::bail!("未知插件操作"),
        }
    }
}

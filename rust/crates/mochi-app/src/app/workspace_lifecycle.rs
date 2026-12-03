//! 管理工作区打开、恢复、监视和更新检查。
use super::*;
use mochi_core::foundation::work_pool;

pub(super) struct DeferredWorkspace {
    root: Option<PathBuf>,
}

impl App {
    pub fn install_capture(&mut self, hwnd: HWND) {
        self.capture = crate::capture_window::Handle::new(hwnd).ok();
        if std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_some()
            || crate::window_launch::current().secondary
        {
            return;
        }
        let key = crate::ui::shortcuts::binding("Ctrl+Shift+Space");
        if let Ok(chord) = crate::ui::shortcuts::Chord::parse(&key) {
            if let Err(error) = self.register_capture_key(chord) {
                if !crate::capture_window::mark_hotkey_notice() {
                    return;
                }
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message(
                        "app.hotkey.quick_capture_registration_failed",
                        &[("key", key), ("error", error.to_string())],
                    ),
                );
            }
        }
    }

    pub(super) fn register_capture_key(&self, chord: crate::ui::shortcuts::Chord) -> Result<()> {
        crate::capture_window::register_hotkey(self.hwnd_raw, chord)
    }

    pub fn initialize_workspace(&mut self, hwnd: HWND, defer: bool) {
        self.hwnd_raw = hwnd.0 as isize;
        if defer {
            let root = self
                .startup_workspace_path()
                .and_then(|path| mochi_core::workspace::WorkspaceService::new(path).ok())
                .map(|service| service.root().to_owned())
                .filter(|path| {
                    path.is_dir() && mochi_core::distribution::validate_workspace(path).is_ok()
                });
            *self
                .web_clipper
                .workspace
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = root.clone();
            self.deferred_workspace = Some(DeferredWorkspace { root });
            crate::ui::shortcuts::load(self.settings.get("keyboard.shortcuts").as_deref());
            self.apply_setting_side_effects("appearance.themeMode");
        } else {
            self.restore_last_workspace(hwnd);
        }
        self.start_clipper_receiver();
    }

    pub(super) fn deferred_workspace_root(&self) -> Option<&Path> {
        self.deferred_workspace.as_ref()?.root.as_deref()
    }

    pub fn activate_workspace(&mut self, hwnd: HWND) {
        if self.deferred_workspace.take().is_some() {
            self.restore_last_workspace(hwnd);
            if !self.shell.has_workspace() {
                *self
                    .web_clipper
                    .workspace
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = None;
            }
            self.start_foreground_services();
        }
    }

    pub fn start_foreground_services(&mut self) {
        if std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_some()
            || crate::window_launch::current().secondary
        {
            return;
        }
        self.start_update_check(false);
        if !crate::desktop_tray::isolated() {
            self.register_clipper_host();
            let context_menu_enabled = app_settings::descriptor("general.windowsContextMenu")
                .is_some_and(|d| matches!(self.app_settings.read(d), SettingValue::Bool(true)));
            work_pool::background()
                .spawn(move || {
                    platform::deep_link::register_mochi_url_protocol();
                    platform::deep_link::register_windows_jump_list();
                    platform::shell_integration::refresh_on_startup(context_menu_enabled);
                })
                .expect("submit worker task");
        }
    }

    fn startup_workspace_path(&self) -> Option<PathBuf> {
        crate::window_launch::current()
            .workspace
            .clone()
            .or_else(|| self.settings.get("workspace.lastPath").map(PathBuf::from))
    }

    /// 工作区打不开时留在欢迎态。由窗口创建或第一次显示时调用。
    fn restore_last_workspace(&mut self, hwnd: HWND) {
        self.load_chrome_settings();
        self.file_icons = self
            .settings
            .keys()
            .into_iter()
            .filter_map(|key| {
                let path = key.strip_prefix("file.icon:")?;
                Some((PathBuf::from(path), self.settings.get(&key)?))
            })
            .collect();
        if let Some(last) = self.startup_workspace_path() {
            let _ = self.open_workspace(hwnd, last, false);
        }
        if let Some(path) = &crate::window_launch::current().document {
            self.open_file_from_ui(path);
        }
        if !crate::window_launch::current().files.is_empty() {
            self.open_external_files_in_tabs(hwnd, &crate::window_launch::current().files);
        }
        if crate::window_launch::current().ai && self.has_mochi_ai() {
            self.state.view = WorkspaceView::MochiAi;
            self.focus = Focus::AiInput;
        }
    }

    fn start_clipper_receiver(&mut self) {
        if crate::window_launch::current().secondary {
            return;
        }
        if mochi_core::distribution::is_store() {
            return;
        }
        if let Err(error) = mochi_core::web_clipper::native::serve(Arc::clone(&self.web_clipper)) {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "app.capture.receiver_start_failed",
                    &[("error", error.to_string())],
                ),
            );
        }
    }

    fn register_clipper_host(&mut self) {
        if mochi_core::distribution::is_store() {
            return;
        }
        if let Err(error) = mochi_core::web_clipper::native::register(&self.settings) {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "app.capture.registration_failed",
                    &[("error", error.to_string())],
                ),
            );
        }
    }

    /// 在后台检查 Pages 静态清单。启动检查保持静默；设置页手动检查会把结果
    /// 写入状态栏，并在发现新版本时打开原生对话框。
    pub fn start_update_check(&mut self, manual: bool) {
        if self.updates.update_rx.is_some() {
            if manual {
                self.updates.update_check_manual = true;
                self.show_global_notice(mochi_i18n::text("app.update.checking"));
            }
            return;
        }
        if !manual && !mochi_core::distribution::is_store() {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let last = self
                .settings
                .get("updates.lastAutomaticCheck")
                .and_then(|value| value.parse::<u64>().ok());
            if last.is_some_and(|last| now >= last && now - last < 24 * 60 * 60) {
                return;
            }
            self.settings
                .set("updates.lastAutomaticCheck", &now.to_string());
        }
        let (tx, rx) = channel();
        self.updates.update_rx = Some(rx);
        self.updates.update_check_manual = manual;
        if manual {
            self.show_global_notice(mochi_i18n::text("app.update.checking"));
        }
        let hwnd_raw = self.hwnd_raw;
        let spawned = work_pool::background().spawn(move || {
            let result = if mochi_core::distribution::is_store() {
                platform::store::check_update()
            } else {
                mochi_core::updates::check_latest_release(env!("CARGO_PKG_VERSION"))
            };
            if tx.send(result).is_ok() && hwnd_raw != 0 {
                // SAFETY: `PostMessageW` 可从任意线程调用；若窗口已销毁，Win32 会安全返回失败而不解引用指针。
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        platform::WM_APP_UPDATE_READY,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });
        if spawned.is_err() {
            self.updates.update_rx = None;
            self.updates.update_check_manual = false;
            if manual {
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::text("app.update.check_thread_start_failed"),
                );
            }
        }
    }

    /// 消费后台更新检查结果。只由窗口消息线程调用。
    pub fn take_update_result(&mut self) {
        let Some(rx) = self.updates.update_rx.as_ref() else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.updates.update_rx = None;
                if self.updates.update_check_manual {
                    self.updates.update_check_manual = false;
                    self.show_global_error_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::text("app.update.check_thread_crashed"),
                    );
                }
                return;
            }
        };
        self.updates.update_rx = None;
        let manual = std::mem::take(&mut self.updates.update_check_manual);
        if mochi_core::distribution::is_store() {
            match result {
                Ok(Some(update)) => self.show_update_dialog(update),
                Ok(None) if manual => {
                    self.show_global_notice(mochi_i18n::text("app.update.store_unavailable"))
                }
                Err(error) if manual => {
                    self.show_global_error_in(crate::ui::notifications::Category::System, error)
                }
                _ => {}
            }
            return;
        }
        match result {
            Ok(Some(update)) => {
                let skipped = self.settings.get("updates.skippedVersion");
                if !manual && skipped.as_deref() == Some(update.latest_version.as_str()) {
                    return;
                }
                let version = update.latest_version.clone();
                self.show_update_dialog(update);
                if manual {
                    self.set_local_status(mochi_i18n::message(
                        "app.update.new_version_notice",
                        &[("version", version.clone())],
                    ));
                } else {
                    self.publish_notification(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::text("app.update.new_version_title"),
                        &mochi_i18n::message(
                            "app.update.new_version_description",
                            &[("version", version.clone())],
                        ),
                    );
                }
            }
            Ok(None) => {
                if manual {
                    self.show_global_notice(mochi_i18n::message(
                        "app.update.already_latest_or_unavailable",
                        &[("version", env!("CARGO_PKG_VERSION").to_owned())],
                    ));
                }
            }
            Err(error) => {
                if manual {
                    self.show_global_error_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::message(
                            "app.update.check_failed",
                            &[("error", error.to_string())],
                        ),
                    );
                }
            }
        }
    }

    pub(super) fn show_update_dialog(&mut self, update: mochi_core::updates::UpdateInfo) {
        if mochi_core::distribution::is_store() {
            self.overlays.dialog = Some(Dialog {
                title: mochi_i18n::text("app.update.store_update_available").into(),
                description: mochi_i18n::message(
                    "app.update.current_store_version",
                    &[("version", env!("CARGO_PKG_VERSION").to_owned())],
                ),
                field: None,
                fields: Vec::new(),
                active_field: 0,
                error: String::new(),
                note: Some(crate::ui::widgets::DialogNote::Markdown {
                    source: update.notes.clone(),
                    scroll: 0.0,
                }),
                buttons: vec![
                    DialogButton {
                        label: mochi_i18n::text("app.common.later").into(),
                        kind: ButtonKind::Ghost,
                        action: DialogAction::DismissAppUpdate,
                    },
                    DialogButton {
                        label: mochi_i18n::text("app.update.open_store").into(),
                        kind: ButtonKind::Primary,
                        action: DialogAction::DownloadAppUpdate,
                    },
                ],
                dismiss: DialogAction::DismissAppUpdate,
                hover: None,
            });
            self.updates.update_available = Some(update);
            self.focus = Focus::Dialog;
            return;
        }
        let latest = update.latest_version.clone();
        let description = if update.release_name.trim().is_empty() {
            mochi_i18n::message(
                "app.update.new_version_notice",
                &[("version", latest.clone())],
            )
        } else {
            format!("{} · v{latest}", update.release_name.trim())
        };
        let note = mochi_i18n::message(
            "app.update.version_details",
            &[
                ("current_version", env!("CARGO_PKG_VERSION").to_owned()),
                ("latest_version", latest.clone()),
                ("notes", update_notes_for_dialog(&update.notes)),
            ],
        );
        self.updates.update_available = Some(update);
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text("app.update.new_version_title").into(),
            description,
            field: None,
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: Some(crate::ui::widgets::DialogNote::Markdown {
                source: note,
                scroll: 0.0,
            }),
            buttons: vec![
                DialogButton {
                    label: mochi_i18n::text("app.update.skip_version").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::SkipAppUpdate,
                },
                DialogButton {
                    label: mochi_i18n::text("app.update.download_and_install").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::DownloadAppUpdate,
                },
            ],
            dismiss: DialogAction::DismissAppUpdate,
            hover: None,
        });
        self.focus = Focus::Dialog;
    }

    /// 下载经过清单摘要校验的安装包。下载完成后，由一个临时 PowerShell
    /// 助手等待当前进程退出、运行安装包并重新启动已安装的原生程序。
    pub(super) fn start_update_download(&mut self) {
        if mochi_core::distribution::is_store() {
            let opened = platform::store::open_store();
            if opened {
                self.show_global_notice(mochi_i18n::text("app.update.store_opened"));
            } else {
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::text("app.update.store_open_failed"),
                );
            }
            return;
        }
        if self.updates.update_download_rx.is_some() {
            self.show_global_notice(mochi_i18n::text("app.update.downloading_package"));
            return;
        }
        let Some(update) = self.updates.update_available.clone() else {
            self.show_global_notice(mochi_i18n::text("app.update.no_download_available"));
            return;
        };
        let (tx, rx) = channel();
        self.updates.update_download_rx = Some(rx);
        self.show_global_notice(mochi_i18n::message(
            "app.update.downloading_version",
            &[("version", update.latest_version.clone())],
        ));
        let hwnd_raw = self.hwnd_raw;
        let spawned = work_pool::background().spawn(move || {
            let result = mochi_core::updates::download_installer(&update);
            if tx.send(result).is_ok() && hwnd_raw != 0 {
                // SAFETY: `PostMessageW` 可从任意线程调用；若窗口已销毁，Win32 会安全返回失败。
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        platform::WM_APP_UPDATE_DOWNLOAD_READY,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });
        if spawned.is_err() {
            self.updates.update_download_rx = None;
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::text("app.update.download_thread_start_failed"),
            );
        }
    }

    /// 消费下载结果；只有已成功保存所有内容时，才退出交给安装助手。
    pub fn take_update_download_result(&mut self) {
        let Some(rx) = self.updates.update_download_rx.as_ref() else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.updates.update_download_rx = None;
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::text("app.update.download_thread_crashed"),
                );
                return;
            }
        };
        self.updates.update_download_rx = None;
        match result {
            Ok(installer) => {
                if !self.prepare_close() {
                    self.show_global_notice(mochi_i18n::text(
                        "app.update.package_ready_save_before_retry",
                    ));
                    return;
                }
                match launch_installer_after_exit(&installer) {
                    Ok(()) => {
                        self.updates.update_available = None;
                        self.close_dialog();
                        if self.hwnd_raw != 0 {
                            // SAFETY: 当前运行在创建该主窗口的 UI 线程上，准备退出并销毁自身窗口句柄。
                            unsafe {
                                let _ = DestroyWindow(HWND(self.hwnd_raw as *mut _));
                            }
                        }
                    }
                    Err(error) => self.show_global_error_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::message(
                            "app.update.installer_helper_start_failed",
                            &[("error", error.to_string())],
                        ),
                    ),
                }
            }
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "app.update.download_or_verify_failed",
                    &[("error", error.to_string())],
                ),
            ),
        }
    }

    pub(super) fn open_workspace(
        &mut self,
        hwnd: HWND,
        path: PathBuf,
        remember: bool,
    ) -> Result<()> {
        if !self.desktop_before_workspace_switch() {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_ABORT,
                mochi_i18n::text("app.workspace.layout_not_saved_title"),
            ));
        }
        self.shell.save_dirty_tabs().map_err(|error| {
            windows::core::Error::new(
                windows::Win32::Foundation::E_FAIL,
                mochi_i18n::message(
                    "app.workspace.save_before_switch_failed",
                    &[("error", error.to_string())],
                ),
            )
        })?;
        self.sync_document_format_changes();
        self.persist_workspace_layout();
        self.shell.tree_view_timer_request(self.side.scroll);
        self.shell.persist_tree_view();
        self.overlays.export_form = None;
        self.overlays.template_picker = None;
        self.finish_object_picker(None);
        self.close_global_import();
        self.close_search();
        // 部分回复必须在旧工作区/旧会话仍有效时保存，不能到 setup_ai 后再收尾。
        self.ai_for_each_surface(|app| {
            app.ai_cancel();
            app.ai.memory_jobs.clear();
            app.ai.follow_up_jobs.clear();
            app.ai.title_jobs.clear();
        });
        self.editor_ai.invalidate();
        self.sched.reports.jobs.clear();
        // HWND 不是 Send，跨线程只能搬裸指针值再重建
        let hwnd_raw = hwnd.0 as isize;
        // SAFETY: `PostMessageW` 仅向窗口消息队列异步投递整数通知，即使窗口已关闭也会安全失败。
        let result = self.shell.open_workspace(&path, move || unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd_raw as *mut _)),
                platform::WM_APP_FILES_CHANGED,
                WPARAM(0),
                LPARAM(0),
            );
        });
        if result.is_ok() {
            self.ensure_cloud_sync();
            self.cancel_document_approval_backup();
            self.sync_hidden_libraries_to_shell();
            self.close_command();
            self.quick_open = Default::default();
            self.apply_setting_side_effects("navigation.collapsed");
            *self
                .web_clipper
                .workspace
                .lock()
                .unwrap_or_else(|e| e.into_inner()) =
                self.shell.workspace().map(|w| w.root.clone());
            if remember {
                self.settings
                    .set("workspace.lastPath", &path.to_string_lossy());
                self.record_recent_workspace(&path);
                let _ = self.settings.flush();
            }
            self.nav = NavState::default();
            self.side = SidebarState::default();
            self.side.scroll = self.shell.tree_view_scroll();
            self.split = split::State::default();
            self.outline.viewport.visible = None;
            self.agent = AgentConfigState::default();
            self.memory_page = AiMemoryState::default();
            let previous_schedule = std::mem::take(&mut self.sched);
            let placement_override = previous_schedule.view.panel_placement_override;
            self.sched.timer_armed = previous_schedule.timer_armed;
            if previous_schedule.reminder_workspace.as_deref()
                == self
                    .shell
                    .workspace()
                    .map(|workspace| workspace.root.as_path())
            {
                self.sched.reminder_workspace = previous_schedule.reminder_workspace;
                self.sched.reminder_cursor = previous_schedule.reminder_cursor;
                self.sched.delivered = previous_schedule.delivered;
            }
            self.sched.view.panel_placement_override = placement_override;
            self.sched.view.panel_docked =
                placement_override.unwrap_or_else(|| self.agenda_panel_default_docked());
            self.views = ViewsState::default();
            self.backlinks.reset();
            self.overlays.menu = None;
            self.overlays.dialog = None;
            self.focus = Focus::Main;
            self.setup_ai(hwnd, &path);
            if !cfg!(test) {
                self.ensure_plugin_host();
                self.enqueue_ocr_workspace_sweep();
                if self.has_mochi_ai() && !crate::window_launch::current().secondary {
                    if let Some(workspace) = self.shell.workspace() {
                        let inbox = AgentInboxService::new(&workspace.root);
                        work_pool::background()
                            .spawn(move || {
                                let _ = inbox.prune_if_large();
                            })
                            .expect("submit worker task");
                    }
                }
            }
            self.restore_workspace_layout();
            self.start_workspace_index(hwnd);
            self.sync_state();
            self.home.reset();
            self.start_home_analytics(hwnd, path);
            self.reload_home_dashboard();
            self.desktop_workspace_changed();
        }
        result.map_err(|e| {
            windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e.to_string())
        })
    }

    /// 索引会读遍全部候选文档，绝不能占用 UI 线程。首帧先展示工作区，再以 Win32
    /// 消息把进度送回绘制循环；搜索/反链在建索引期间可能稍后才出现，但窗口可继续使用。
    pub(super) fn start_workspace_index(&mut self, hwnd: HWND) {
        let Some(index) = self
            .shell
            .workspace()
            .map(|workspace| Arc::clone(&workspace.index))
        else {
            return;
        };
        self.workspace_index_generation = self.workspace_index_generation.wrapping_add(1);
        let generation = self.workspace_index_generation;
        let (tx, rx) = channel();
        self.workspace_index_rx = Some(rx);

        self.show_global_progress(mochi_i18n::text("app.search.indexing"), 0, 0);

        let hwnd_raw = hwnd.0 as isize;
        work_pool::background()
            .spawn(move || {
                let progress_tx = tx.clone();
                let result = index.run_full_index_with_progress(|progress| {
                    let _ = progress_tx.send((generation, WorkspaceIndexEvent::Progress(progress)));
                    // SAFETY: `PostMessageW` 支持跨线程投递；无窗口快照模式或窗口已销毁时由系统安全忽略。
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as *mut _)),
                            platform::WM_APP_INDEX_READY,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                });
                let _ = tx.send((
                    generation,
                    WorkspaceIndexEvent::Finished(result.map_err(|error| error.to_string())),
                ));
                // SAFETY: `PostMessageW` 支持跨线程投递；无窗口快照模式或窗口已销毁时由系统安全忽略。
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        platform::WM_APP_INDEX_READY,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            })
            .expect("submit worker task");
    }

    /// 清空已到达的进度消息。只在后台线程完成后读取 `indexed_file_count`，避免 UI
    /// 为了更新数字而竞争 SQLite 锁。
    pub fn take_workspace_index_updates(&mut self) {
        let events: Vec<_> = self
            .workspace_index_rx
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        for (generation, event) in events {
            if generation != self.workspace_index_generation {
                continue;
            }
            match event {
                WorkspaceIndexEvent::Progress(progress) => {
                    self.show_global_progress(
                        mochi_i18n::text("app.search.indexing"),
                        progress.processed,
                        progress.total,
                    );
                }
                WorkspaceIndexEvent::Finished(result) => {
                    self.workspace_index_rx = None;
                    self.invalidate_quick_open_catalog();
                    match result {
                        Ok(updated) => {
                            self.shell.refresh_status();
                            self.show_global_notice(mochi_i18n::message(
                                "app.search.index_ready",
                                &[("updated_count", updated.to_string())],
                            ));
                        }
                        Err(error) => {
                            self.show_global_error_in(
                                crate::ui::notifications::Category::System,
                                mochi_i18n::message(
                                    "app.search.index_failed",
                                    &[("error", error.to_string())],
                                ),
                            );
                        }
                    }
                    break;
                }
            }
        }
    }

    pub fn open_workspace_dialog(&mut self, hwnd: HWND) {
        let Some(picked) = platform::pick_folder(hwnd) else {
            return;
        };
        let (path, created_subfolder) =
            super::welcome_onboarding::resolve_safe_workspace_target(&picked)
                .unwrap_or((picked, false));
        match self.open_workspace(hwnd, path.clone(), true) {
            Ok(()) if created_subfolder => {
                let folder_name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "Inkcove".to_string());
                self.show_global_notice(mochi_i18n::message(
                    "common.workspace.created_subfolder",
                    &[("name", folder_name)],
                ));
            }
            Ok(()) => {}
            Err(e) => {
                eprintln!("打开工作区失败: {e}");
            }
        }
    }

    /// 在后台线程算首页快照。
    ///
    /// 该统计需扫描全工作区并读取完整活动日志，耗时较长，
    /// 因此放入后台线程计算以避免阻塞 UI 线程，完成后投递消息通知 UI 线程取回结果。
    pub(super) fn start_home_analytics(&mut self, hwnd: HWND, root: PathBuf) {
        let (tx, rx) = channel();
        self.home_rx = Some(rx);
        self.home_dirty = false;
        let hwnd_raw = hwnd.0 as isize;
        work_pool::background()
            .spawn(move || {
                let snapshot = mochi_core::analytics::build(&root, None, chrono::Local::now());
                // 发送失败说明 UI 侧已经换了工作区，直接丢弃，不要 panic
                if tx.send(snapshot).is_ok() {
                    // SAFETY: `PostMessageW` 支持跨线程投递；窗口无效时由 Win32 安全返回错误。
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as *mut _)),
                            platform::WM_APP_HOME_READY,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            })
            .expect("submit worker task");
    }

    /// 取回后台算好的首页快照。
    pub fn take_home_analytics(&mut self) {
        if let Some(snapshot) = self.home_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.home_rx = None;
            self.home.set_analytics(snapshot);
            self.reload_home_dashboard();
        }
    }

    /// 记录会影响首页统计的一次活动，并在首页打开时立即安排重新统计。
    /// 埋点写入失败不能影响用户原本的保存/发送操作。
    pub(super) fn record_home_activity(
        &mut self,
        input: mochi_core::analytics::events::ActivityInput,
    ) {
        let Some(root) = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone())
        else {
            return;
        };
        if !mochi_core::analytics::events::record_input(&root, &input) {
            return;
        }
        self.home_dirty = true;
        if self.state.view == WorkspaceView::Home && self.home_rx.is_none() {
            self.start_home_analytics(HWND(self.hwnd_raw as *mut _), root);
        }
    }

    pub(super) fn dirty_text_save_activities(&self) -> Vec<TextSaveActivity> {
        self.shell
            .tabs()
            .iter()
            .filter(|tab| tab.dirty())
            .filter_map(|tab| {
                let path = tab.path()?.to_path_buf();
                let after_words = mochi_core::word_count::count_words(tab.buffer()?.text());
                let before_words = std::fs::read_to_string(&path)
                    .map(|content| mochi_core::word_count::count_words(&content))
                    .unwrap_or(0);
                Some(TextSaveActivity {
                    path,
                    before_words,
                    after_words,
                })
            })
            .collect()
    }

    pub(super) fn active_text_save_activity(&self) -> Option<TextSaveActivity> {
        let active_path = self.active_file_path()?;
        self.dirty_text_save_activities()
            .into_iter()
            .find(|activity| activity.path == active_path)
    }

    pub(super) fn record_text_save_activities(&mut self, activities: Vec<TextSaveActivity>) {
        for activity in activities {
            self.record_home_activity(mochi_core::analytics::events::ActivityInput {
                kind: Some(mochi_core::analytics::events::ActivityEventType::FileSave),
                path: Some(activity.path.to_string_lossy().into_owned()),
                words: Some(activity.after_words as f64),
                words_delta: Some(activity.after_words as f64 - activity.before_words as f64),
                ..Default::default()
            });
        }
    }

    /// 外部文件变更到达。
    pub fn on_files_changed(&mut self) {
        self.poll_document_approval_backup();
        self.invalidate_quick_open_catalog();
        self.console_poll_jobs();
        self.ai_for_each_surface(|app| {
            app.console_agent_requests(HWND(app.hwnd_raw as *mut _));
            app.canvas_agent_requests();
            app.desktop_agent_requests();
        });
        self.home_dirty = true;
        let mut new_subdocument_parents = Vec::new();
        let mut file_hints = Vec::new();
        use mochi_core::watcher::{WatchChangeType, WatchEvent};
        self.ai_for_each_surface(|app| {
            if let Some(host) = &app.ai.host {
                for change in host.take_file_changes() {
                    match change {
                        mochi_core::ai::tools::host::FileChange::Write { path } => {
                            file_hints.push(WatchEvent::new(WatchChangeType::Change, path));
                        }
                        mochi_core::ai::tools::host::FileChange::Rename { path, new_path } => {
                            let is_dir = Path::new(&new_path).is_dir();
                            file_hints.push(WatchEvent::renamed(path, new_path, is_dir));
                        }
                        mochi_core::ai::tools::host::FileChange::Delete { path } => {
                            file_hints.push(WatchEvent::new(WatchChangeType::Unlink, path));
                        }
                        mochi_core::ai::tools::host::FileChange::SubDocumentCreate {
                            parent_path,
                            path,
                        } => {
                            new_subdocument_parents.push(PathBuf::from(parent_path));
                            file_hints.push(WatchEvent::new(WatchChangeType::Add, path));
                        }
                        mochi_core::ai::tools::host::FileChange::FolderCreate { path } => {
                            file_hints.push(WatchEvent::new(WatchChangeType::AddDir, path));
                        }
                    }
                }
            }
        });
        self.shell.reconcile_file_events(file_hints);
        let file_changes: crate::shell::FileEventOutcome = self.shell.consume_file_events();
        for event in &file_changes.events {
            match event.kind {
                WatchChangeType::Add | WatchChangeType::Change | WatchChangeType::Unlink => {
                    self.renderer.invalidate_local_image(&event.path, false);
                }
                WatchChangeType::AddDir | WatchChangeType::UnlinkDir => {
                    self.renderer.invalidate_local_image(&event.path, true);
                }
                WatchChangeType::Rename => {
                    if let Some(old_path) = &event.old_path {
                        self.renderer.invalidate_local_image(old_path, false);
                    }
                    self.renderer.invalidate_local_image(&event.path, false);
                }
                WatchChangeType::RenameDir => {
                    if let Some(old_path) = &event.old_path {
                        self.renderer.invalidate_local_image(old_path, true);
                    }
                    self.renderer.invalidate_local_image(&event.path, true);
                }
            }
        }
        self.plugin_file_events(&file_changes.events);
        self.automation_file_events(&file_changes.events);
        self.sync_document_format_changes();
        if file_changes.changed {
            if let Some(ws) = self.shell.workspace() {
                crate::app::retrieval_engine::invalidate_workspace_retrieval(&ws.root);
            }
            if !cfg!(test)
                && file_changes
                    .events
                    .iter()
                    .any(|ev| mochi_core::image_ocr::is_indexable_raster_image(Path::new(&ev.path)))
            {
                self.enqueue_ocr_workspace_sweep();
            }
            self.doc.invalidate();
            self.source.invalidate();
            self.invalidate_workspace_panes();
            self.persist_workspace_layout();
        }
        self.load_backlinks();
        let pdf_paths = self
            .shell
            .tabs()
            .iter()
            .filter(|t| t.is_pdf())
            .filter_map(|t| t.path().map(Path::to_path_buf))
            .collect::<Vec<_>>();
        for path in pdf_paths {
            let items = sidecars::load_pdf_annotations(&path.to_string_lossy()).annotations;
            if let Some(viewer::Content::Pdf(s)) = self.viewer_content_for(&path) {
                s.annotations.items = items;
                if s.annotations.selected().is_none() {
                    s.annotations.selected = None;
                }
            }
        }
        self.shell.refresh_tree();
        for parent in new_subdocument_parents {
            self.shell.expand(&parent);
        }
        self.shell.refresh_status();
        let mut visible_files_changed = self.shell.refresh_visible_files(None);
        for visible_path in self.visible_workspace_paths() {
            visible_files_changed |= self
                .shell
                .refresh_visible_files(Some(visible_path.as_path()));
        }
        if visible_files_changed {
            self.doc.invalidate();
            self.source.invalidate();
            self.invalidate_workspace_panes();
        }
        self.refresh_open_folder_bases();
        self.sync_state();
        if file_changes.conflict {
            self.show_global_notice(mochi_i18n::text(
                "app.file.external_change_unsaved_edits_kept",
            ));
        }
        if !file_changes.index_errors.is_empty() {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                file_changes.index_errors.join("；"),
            );
        }
        // 伴生文件（评论/挂载/收件箱）可能被别的进程改了，当前面板重读一遍
        self.refresh_right_panel();
        // 日程文件（schedule/*.json）同理：其他进程或 AI 工具写入后要重新加载
        if self.sched.view.data.is_some() {
            self.agenda_refresh_if_stale();
        }
        // 收件箱（快速捕获窗写进来的）与最近文档（mtime 变了）
        if self.views.inbox.loaded && self.views.inbox.editing.is_none() {
            self.reload_inbox();
        }
        if self.views.recent.loaded {
            self.reload_recent();
        }
        if self.views.favorites.loaded {
            self.reload_favorites();
        }
        if self.state.view == WorkspaceView::Home {
            self.reload_home_dashboard();
        }
    }

    /// 检查当前面板数据是否与活动文件匹配，不一致时重新加载（在切换标签后调用）。
    pub(super) fn refresh_right_panel_if_stale(&mut self) {
        let active = self.right_panel_file_path();
        let history_active = active
            .as_ref()
            .zip(self.panels.version.preview_path.as_ref())
            .is_some_and(|(active, preview)| active == preview)
            .then(|| {
                self.panels
                    .version
                    .preview_origin
                    .clone()
                    .or_else(|| active.clone())
            })
            .flatten()
            .or_else(|| active.clone());
        let stale = match self.state.right_panel {
            RightPanel::VersionHistory => {
                !self.panels.version.workspace_scope && self.panels.version.source != history_active
            }
            RightPanel::Comments => self.panels.comments.source != active,
            RightPanel::DocumentMounts => self.panels.mounts.source != active,
            _ => false,
        };
        if stale {
            if self.state.right_panel == RightPanel::VersionHistory {
                self.close_time_machine_diff();
            }
            self.refresh_right_panel();
        }
    }

    /// 把 `Shell` 的状态投影到 `ChromeState`。
    ///
    /// 仅作单向投影：`ChromeState` 只作为绘制快照，不充当真实数据源，以免双源状态失步。
    pub(super) fn sync_state(&mut self) {
        self.refresh_document_unread();
        self.sync_document_format_changes();
        self.reconcile_split();
        self.protect_workspace_tabs();
        self.load_editor_comments();
        self.status_bar.stats = None;
        self.state.workspace_name = self.shell.workspace().map(|ws| ws.name.clone());
        let mode = if gfx::low_memory_mode() {
            mochi_i18n::text("app.render.software_rasterizer")
        } else {
            "GPU"
        };
        self.state.status_text = format!("{} · {mode}", self.shell.status());
        self.sync_right_panel_context();
        self.prune_pdf_jobs();
        let open_documents: Vec<&Path> = self
            .shell
            .tabs()
            .iter()
            .filter(|tab| tab.buffer().is_some())
            .filter_map(|tab| tab.path())
            .collect();
        let closed_documents = open_documents.len() < self.open_document_count;
        self.open_document_count = open_documents.len();
        self.doc.retain_open_documents(&open_documents);
        for pane in self.split.panes.values_mut() {
            pane.doc.retain_open_documents(&open_documents);
        }
        if open_documents.is_empty() {
            self.source = SourcePane::default();
            for pane in self.split.panes.values_mut() {
                pane.source = SourcePane::default();
            }
        }
        if closed_documents {
            platform::trim_process_working_set();
        }
        // 收件箱徽标。读一个小 JSON，便宜；快速捕获窗写进来后靠文件监听触发重算
        self.nav.inbox_count = self
            .shell
            .workspace()
            .map(|ws| CaptureService::new(&ws.root).count_inbox())
            .unwrap_or(0);
        self.refresh_right_panel_if_stale();
        if self.desktop.previewing_draft && !self.desktop_manager_active() {
            self.desktop_sync_windows();
        }
        if self.backlinks.view.source != self.link_source() {
            self.load_backlinks();
        }
        self.sync_native_window_title();
    }

    /// 解析当前主区应显示的内容，绘制、点击与滚轮分发均以此为准，详见 [`MainContent::resolve`]。
    pub(super) fn content(&self) -> MainContent {
        if self.state.view == WorkspaceView::Editor
            && self
                .shell
                .active()
                .is_some_and(|tab| matches!(tab.kind, TabKind::Library { .. }))
        {
            return MainContent::NoTab;
        }
        let facts = self.shell.active_tab().map(|index| TabFacts {
            index,
            source_mode: self
                .shell
                .active()
                .map(|t| t.source_mode())
                .unwrap_or(false),
            special: self
                .shell
                .active()
                .map(|t| !matches!(t.kind, TabKind::File { .. }))
                .unwrap_or(false),
        });
        MainContent::resolve(
            &self.state,
            self.shell.has_workspace() || !self.shell.tabs().is_empty(),
            facts,
        )
    }

    /// 导航轨里当前高亮的入口。
    pub(super) fn nav_active(&self) -> Option<NavItem> {
        match self.state.view {
            WorkspaceView::Home => Some(NavItem::Home),
            WorkspaceView::Inbox => Some(NavItem::Inbox),
            WorkspaceView::Recent => Some(NavItem::Recent),
            WorkspaceView::Templates => Some(NavItem::Templates),
            WorkspaceView::Marketplace | WorkspaceView::DesktopCards => None,
            WorkspaceView::Plugin => None,
            WorkspaceView::Peers => Some(NavItem::Peers),
            WorkspaceView::Schedule => Some(NavItem::Schedule),
            WorkspaceView::MochiAi => Some(NavItem::MochiAi),
            WorkspaceView::QuickNote => Some(NavItem::QuickNote),
            WorkspaceView::AgentConfig | WorkspaceView::AiMemory => Some(NavItem::MochiAi),
            WorkspaceView::Automations => Some(NavItem::Automations),
            WorkspaceView::Graph => Some(NavItem::Graph),
            WorkspaceView::Editor => match self.shell.active().map(|t| &t.kind) {
                Some(TabKind::Settings { .. }) => None,
                _ if self.shell.favorites_selected() => Some(NavItem::Favorites),
                _ => Some(NavItem::Knowledge),
            },
        }
    }

    /// 导航轨的模型：全部从 `Shell` 与 `NavState` 投影。
    #[allow(clippy::type_complexity)]
    pub(super) fn nav_types(&self) -> (Vec<(String, String)>, Vec<(String, String)>) {
        match self.shell.workspace() {
            Some(ws) => (
                ws.library_types
                    .iter()
                    .map(|t| (t.id.clone(), t.name.clone()))
                    .collect(),
                ws.libraries
                    .iter()
                    .map(|l| (l.kind.clone(), l.name.clone()))
                    .collect(),
            ),
            None => (Vec::new(), Vec::new()),
        }
    }

    /// 当前标签的可绘制投影。
    pub(super) fn tab_projection(&self) -> Vec<tab_bar::Tab> {
        let favorites = self.favorite_keys();
        self.shell
            .tabs()
            .iter()
            .map(|t| tab_bar::Tab {
                title: t.display_title(),
                dirty: t.dirty(),
                pinned: t.pinned,
                favorite: t.path().is_some_and(|path| {
                    favorites.contains(&crate::ui::tree_preferences::path_key(path))
                }),
                preview: t.is_preview(),
            })
            .collect()
    }

    /// 搭一次外壳并记下侧栏内容区。输入处理与绘制共用，两边不会算出不同的坐标。
    pub(super) fn build_chrome(&mut self) -> Chrome {
        // `outline_mode` resolves the temporary AI-open placement from settings without
        // persisting that projection. Keep the chrome snapshot and editor layout in sync.
        self.sync_right_panel_context();
        self.state.agenda_panel_docked = self.state.view == WorkspaceView::Schedule
            && self.sched.view.write_mode
            && self.sched.view.panel_docked
            && (self.sched.view.panel.is_some()
                || self.state.right_panel == RightPanel::AgendaInspector);
        let mut state = self.state.clone();
        if self.workspace_panes_visible() {
            state.view = WorkspaceView::Editor;
        }
        let chrome = Chrome::build(&state, self.renderer.viewport());
        self.tree_area = chrome.tree.rect(chrome.sidebar);
        chrome
    }

    pub(super) fn now_ms() -> i64 {
        mochi_core::jstime::now_millis()
    }

    /// 小记复用普通编辑器，同时保留固定入口及升级后的文档身份。
    pub(super) fn ensure_quick_note_tab(&mut self) -> bool {
        let Some(ws) = self.shell.workspace() else {
            return false;
        };
        if self.shell.active().is_some_and(|tab| {
            tab.buffer().is_some()
                && tab.path().is_some_and(|path| {
                    path == ws.root.join("小记.md") || path == ws.root.join("小记.mc")
                })
        }) {
            return true;
        }
        let result = views::quick_note::ensure(&ws.root);
        let error = match result {
            Ok(path) if self.open_file_from_ui(&path) => {
                self.invalidate_main();
                self.sync_state();
                return true;
            }
            Ok(_) => self.shell.status().to_owned(),
            Err(error) => error.to_string(),
        };
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text("app.quick_note.open_failed_title").into(),
            description: error,
            field: None,
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: None,
            buttons: vec![DialogButton {
                label: mochi_i18n::text("app.common.ok").into(),
                kind: ButtonKind::Primary,
                action: DialogAction::Dismiss,
            }],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
        false
    }
}

//! 第三方代码插件在应用中的运行时：创建插件宿主、把界面事件翻译成钩子、
//! 执行插件请求的界面动作，并绘制插件贡献的状态栏项与视图。
//!
//! 插件代码运行在 `mochi-plugin-host` 的 QuickJS 隔离线程中；这里只做界面线程侧的
//! 衔接。插件提交请求后通过 `WM_APP_PLUGINS` 唤醒界面线程，由 [`App::poll_plugins`] 处理。
use super::*;
use mochi_core::plugins::{Installed, PluginSlot, RegisteredSlot, SlotContribution};
use mochi_plugin_host::{trust, Alignment, HostOptions, PluginHost, RegistryServices, UiRequest};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

const DOCUMENT_SYNC_INTERVAL: Duration = Duration::from_secs(1);
const STATUS_ITEM_MIN_WIDTH: f32 = 40.0;
const SLOT_CACHE_TTL: Duration = Duration::from_secs(2);
const STATUS_ITEM_MAX_WIDTH: f32 = 220.0;

/// 墨池内置命令与插件命令 id 的对应关系（`mochi.commands.execute('mochi.splitRight')`）。
const BUILTIN_ACTIONS: &[(CommandAction, &str)] = &[
    (CommandAction::NewFile, "mochi.newFile"),
    (CommandAction::NewFolder, "mochi.newFolder"),
    (CommandAction::NewLinkFile, "mochi.newLinkFile"),
    (CommandAction::NewBase, "mochi.newBase"),
    (CommandAction::ToggleSidebar, "mochi.toggleSidebar"),
    (CommandAction::ToggleSourceMode, "mochi.toggleSourceMode"),
    (CommandAction::SplitRight, "mochi.splitRight"),
    (CommandAction::SplitDown, "mochi.splitDown"),
    (CommandAction::PaneAi, "mochi.paneAi"),
    (CommandAction::NextPane, "mochi.nextPane"),
    (CommandAction::CloseSplit, "mochi.closeSplit"),
    (CommandAction::QuickOpen, "mochi.quickOpen"),
    (CommandAction::GlobalSearch, "mochi.globalSearch"),
    (CommandAction::ToggleAiPanel, "mochi.toggleAiPanel"),
    (CommandAction::VersionHistory, "mochi.versionHistory"),
    (CommandAction::GoHome, "mochi.goHome"),
    (CommandAction::GoSchedule, "mochi.goSchedule"),
    (CommandAction::GoPomodoro, "mochi.goPomodoro"),
    (CommandAction::GoInbox, "mochi.goInbox"),
    (CommandAction::GoGraph, "mochi.goGraph"),
    (CommandAction::GoTemplates, "mochi.goTemplates"),
    (CommandAction::GoWorkflows, "mochi.goWorkflows"),
    (CommandAction::ToggleTheme, "mochi.toggleTheme"),
    (CommandAction::ExportPdf, "mochi.exportPdf"),
    (CommandAction::ExportShareCard, "mochi.exportShareCard"),
    (
        CommandAction::ImportExternalFiles,
        "mochi.importExternalFiles",
    ),
    (CommandAction::Settings, "mochi.settings"),
];

pub(super) fn builtin_command_id(action: CommandAction) -> &'static str {
    BUILTIN_ACTIONS
        .iter()
        .find(|(a, _)| *a == action)
        .map(|(_, id)| *id)
        .unwrap_or("mochi.unknown")
}

pub(super) fn builtin_action_by_id(id: &str) -> Option<CommandAction> {
    builtin_action(id)
}

fn builtin_action(id: &str) -> Option<CommandAction> {
    BUILTIN_ACTIONS
        .iter()
        .find(|(_, name)| *name == id)
        .map(|(action, _)| *action)
}

/// 界面线程上观察到的文档状态，用来把变化翻译成 `document.*` 事件。
#[derive(Default)]
struct Observed {
    primed: bool,
    open: BTreeMap<PathBuf, String>,
    active: Option<(Option<PathBuf>, String)>,
    settings_revision: u64,
    /// 上次同步到 AI 宿主快照的文档状态：（当前路径、是否未保存、内容代数、标签数）。
    document_key: Option<(Option<PathBuf>, bool, u64, usize)>,
    document_synced: Option<Instant>,
}

/// 已绘制的插件视图：命中区域按视图分组，点击时回传给对应插件。
pub(super) struct PaintedView {
    pub(super) plugin: String,
    pub(super) view: String,
    area: Rect,
    pub(super) hits: Vec<crate::ui::plugin_view::Hit>,
    /// 视图里的输入框（Tab 顺序、回车提交、多行输入的区域）。
    pub(super) fields: Vec<crate::ui::plugin_view::PaintedField>,
    /// 标题栏的 `view/title` 命令按钮。
    pub(super) title_hits: Vec<(Rect, String)>,
    height: f32,
}

#[derive(Default)]
pub(super) struct PluginRuntime {
    pub(super) host: Option<PluginHost>,
    /// 与 AI 宿主共享：AI 每次运行时从这里取插件工具与 Skill。
    pub(super) slot: ai_runtime::PluginSlot,
    observed: Observed,
    status_hits: Vec<(Rect, String)>,
    /// 本帧绘制的状态栏项与悬停提示（`tooltip`，没有时为被截断的完整文字）。
    status_tips: Vec<(Rect, String)>,
    status_hover: Option<usize>,
    /// 本帧实际绘制出来的状态栏项 `(插件 id, 项 id)`。
    pub(super) status_painted: Vec<(String, String)>,
    /// 文件栏底部插件入口：`(区域, 插件 id, 视图 id)`。
    sidebar_hits: Vec<(Rect, String, String)>,
    pub(super) views: Vec<PaintedView>,
    scroll: HashMap<(String, String), f32>,
    slots: RefCell<Option<(Instant, u64, Vec<RegisteredSlot>)>>,
    /// 各视图的输入框状态（光标、选区）；值本身在宿主的视图状态里。
    pub(super) view_fields:
        HashMap<(String, String), HashMap<String, crate::ui::plugin_view::ViewField>>,
    pub(super) field_focus: Option<super::plugin_view_input::FieldFocus>,
    pub(super) prompts: std::collections::VecDeque<super::plugin_view_input::PendingPrompt>,
    pub(super) active_prompt: Option<super::plugin_view_input::ActivePrompt>,
    pub(super) select: Option<super::plugin_view_input::PendingSelect>,
    pub(super) ext: super::plugin_extensions::ExtensionState,
    pub(super) manage: super::plugin_manage::ManageState,
    pub(super) surfaces: super::native_surfaces::SurfaceState,
    pub(super) pack_cache: Cell<Option<(u64, mochi_core::official_packs::InstalledPacks)>>,
    ui: PluginUiState,
}

struct PluginUiState {
    preview: Option<String>,
    workspace: Option<String>,
    workspace_view: Option<String>,
    right_panel: Option<(String, String)>,
    right_area: Rect,
}

impl Default for PluginUiState {
    fn default() -> Self {
        Self {
            preview: None,
            workspace: None,
            workspace_view: None,
            right_panel: None,
            right_area: Rect::ZERO,
        }
    }
}

impl PluginRuntime {
    pub(super) fn preview_id(&self) -> Option<&str> {
        self.ui.preview.as_deref()
    }

    pub(super) fn set_preview(&mut self, id: Option<String>) {
        self.ui.preview = id;
    }

    pub(super) fn workspace_id(&self) -> Option<&str> {
        self.ui.workspace.as_deref()
    }

    pub(super) fn set_workspace(&mut self, id: impl Into<String>) {
        self.ui.workspace = Some(id.into());
        self.ui.workspace_view = None;
    }

    pub(super) fn workspace_view_id(&self) -> Option<&str> {
        self.ui.workspace_view.as_deref()
    }

    pub(super) fn set_workspace_view(
        &mut self,
        plugin: impl Into<String>,
        view: impl Into<String>,
    ) {
        self.ui.workspace = Some(plugin.into());
        self.ui.workspace_view = Some(view.into());
    }

    pub(super) fn selected_right_panel(&self) -> Option<(String, String)> {
        self.ui.right_panel.clone()
    }

    pub(super) fn select_right_panel(
        &mut self,
        plugin: impl Into<String>,
        title: impl Into<String>,
    ) {
        self.ui.right_panel = Some((plugin.into(), title.into()));
    }

    pub(super) fn right_area(&self) -> Rect {
        self.ui.right_area
    }

    pub(super) fn set_right_area(&mut self, area: Rect) {
        self.ui.right_area = area;
    }
}

impl Drop for PluginRuntime {
    fn drop(&mut self) {
        let shared_host = self.slot.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(host) = self.host.take().or(shared_host) {
            mochi_core::workflows::plugin_nodes::unregister(host.root());
            host.shutdown();
        }
    }
}

impl App {
    /// 打开工作区后启动该工作区的插件宿主；旧工作区的插件先收到 `workspace.willClose`。
    pub(super) fn ensure_plugin_host(&mut self) {
        if let Some(old) = self.plugins.host.take() {
            mochi_core::workflows::plugin_nodes::unregister(old.root());
            old.shutdown();
        }
        self.plugins.ext = Default::default();
        crate::ui::theme::set_plugin_theme(None);
        crate::ui::icons::set_overrides(&[]);
        crate::ui::highlight::set_plugin_syntaxes(Vec::new());
        *self.plugins.slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.shell.set_save_filter(None);
        self.plugins.observed = Observed::default();
        self.plugins.slots.replace(None);
        self.plugins.view_fields.clear();
        self.plugins.field_focus = None;
        self.plugins.prompts.clear();
        self.plugins.active_prompt = None;
        self.plugins.select = None;
        self.reload_native_surface_dlls();
        if std::env::var_os("MOCHI_DISABLE_PLUGINS").is_some() {
            return;
        }
        let Some(ws) = self.shell.workspace() else {
            return;
        };
        let root = ws.root.clone();
        let index = Arc::clone(&ws.index);
        let git = Arc::clone(&ws.git);
        let registry = match self.ai.host.clone() {
            Some(host) => ai_runtime::plugin_tool_registry(
                &root,
                host,
                Arc::clone(&self.settings),
                index,
                git,
            ),
            None => return,
        };
        let model_settings = Arc::clone(&self.settings);
        let services = Arc::new(RegistryServices::new(&root, registry).with_model(Arc::new(
            move || {
                // mochi.ai.run 使用用户当前的模型；命令行 Agent 后端不用于无界面子任务。
                let provider =
                    ai_runtime::load_provider(&model_settings).filter(|p| !p.is_cli_backend())?;
                Some(Box::new(mochi_core::ai::service::AiService::with_cancel(
                    provider,
                    Arc::new(std::sync::atomic::AtomicBool::new(false)),
                ))
                    as Box<dyn mochi_core::ai::agent_runner::ModelClient>)
            },
        )));
        let settings = Arc::clone(&self.settings);
        let revoked_settings = Arc::clone(&self.settings);
        let revoked_root = root.clone();
        let trust_root = root.clone();
        let hwnd_raw = self.hwnd_raw;
        let development_paths = trust::development_paths(&self.settings);
        let host = PluginHost::start(
            services,
            HostOptions {
                trusted: Arc::new(move |id, fingerprint| {
                    trust::is_trusted(&settings, &trust_root, id, fingerprint)
                }),
                watch_development: !development_paths.is_empty(),
                revoked: Arc::new(move |id| {
                    trust::revoked_permissions(&revoked_settings, &revoked_root, id)
                }),
                development_paths,
                waker: Arc::new(move || {
                    if hwnd_raw != 0 {
                        // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(hwnd_raw as *mut _)),
                                platform::WM_APP_PLUGINS,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }),
            },
        );
        let filter_host = host.clone();
        self.shell
            .set_save_filter(Some(Arc::new(move |path, content| {
                if !filter_host.has_interceptors("document.willSave") {
                    return None;
                }
                let outcome = filter_host.filter(
                    "document.willSave",
                    json!({ "path": path, "content": content }),
                );
                outcome
                    .payload
                    .get("content")
                    .and_then(Value::as_str)
                    .filter(|text| *text != content)
                    .map(str::to_owned)
            })));
        self.register_plugin_workflow_nodes(&host, &root);
        *self.plugins.slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(host.clone());
        self.plugins.host = Some(host);
    }

    pub(super) fn plugin_host(&self) -> Option<&PluginHost> {
        self.plugins.host.as_ref()
    }

    /// 处理插件请求；返回是否需要重绘。
    pub fn poll_plugins(&mut self) -> bool {
        let managed = self.poll_plugin_manage();
        let Some(host) = self.plugins.host.clone() else {
            return managed;
        };
        self.plugins.slots.replace(None);
        for request in host.drain_requests() {
            self.handle_plugin_request(&host, request);
        }
        true
    }

    fn plugin_display_name(&self, id: &str) -> String {
        if id == "host" {
            return "Inkcove".to_owned();
        }
        self.plugin_host()
            .and_then(|host| host.with_registry(|r| r.plugins.get(id).map(|p| p.name.clone())))
            .unwrap_or_else(|| id.to_owned())
    }

    fn handle_plugin_request(&mut self, host: &PluginHost, request: UiRequest) {
        match request {
            UiRequest::Notify {
                plugin,
                level,
                message,
            } => {
                let text = format!("{}：{}", self.plugin_display_name(&plugin), message);
                let category = crate::ui::notifications::Category::Automation;
                if level == "error" {
                    self.show_global_error_in(category, text);
                } else {
                    self.show_global_notice_in(category, text);
                }
            }
            UiRequest::ExecuteBuiltin { command, .. } => {
                // 宿主已经运行过 `command.willExecute` 拦截器并会广播 `command.executed`。
                if command == "mochi.save" {
                    self.save_active();
                } else if command == super::plugin_extensions::FORMAT_COMMAND {
                    self.plugin_format_document();
                } else if let Some(action) = builtin_action(&command) {
                    self.run_command_action_unhooked(action);
                }
            }
            UiRequest::OpenFile { path, .. } => {
                self.open_file_from_ui(&path);
            }
            UiRequest::OpenView { plugin, view } => self.open_plugin_view(host, &plugin, &view),
            UiRequest::Prompt {
                plugin,
                ticket,
                kind,
                options,
            } => {
                self.plugins
                    .prompts
                    .push_back(super::plugin_view_input::PendingPrompt {
                        plugin,
                        ticket,
                        kind,
                        options,
                    });
            }
            UiRequest::InsertText { text, .. } => {
                if self.editing_file() {
                    self.insert_clipboard_content(&text, true);
                    self.invalidate_main();
                }
            }
        }
    }

    pub(super) fn open_plugin_view(&mut self, host: &PluginHost, plugin: &str, view: &str) {
        let Some(contribution) = host.with_registry(|r| {
            r.views
                .iter()
                .find(|v| v.plugin == plugin && v.contribution.id == view)
                .map(|v| v.contribution.clone())
        }) else {
            return;
        };
        match contribution.slot {
            PluginSlot::Navigation => {
                self.plugins
                    .set_workspace_view(plugin.to_owned(), view.to_owned());
                self.state.view = WorkspaceView::Plugin;
            }
            _ => {
                self.plugins
                    .select_right_panel(plugin.to_owned(), contribution.title.clone());
                self.state.ai_panel_open = true;
                self.set_right_panel(RightPanel::Plugin);
            }
        }
        host.request_view(plugin, view);
        self.invalidate_main();
    }

    /// 打开插件声明的第一个视图；插件未运行或没有视图时返回 `false`。
    pub(super) fn open_first_plugin_view(&mut self, plugin: &str) -> bool {
        let Some(host) = self.plugins.host.clone() else {
            return false;
        };
        let view = host.with_registry(|r| {
            let active = r.plugins.get(plugin).is_some_and(|p| {
                !matches!(
                    p.state,
                    mochi_plugin_host::PluginState::Disabled
                        | mochi_plugin_host::PluginState::Untrusted
                        | mochi_plugin_host::PluginState::Failed(_)
                        | mochi_plugin_host::PluginState::Halted(_)
                )
            });
            active
                .then(|| {
                    r.views
                        .iter()
                        .find(|v| v.plugin == plugin)
                        .map(|v| v.contribution.id.clone())
                })
                .flatten()
        });
        let Some(view) = view else {
            return false;
        };
        self.open_plugin_view(&host, plugin, &view);
        true
    }

    /// 每帧调用：把文档打开、关闭、切换、保存与设置变化广播给插件。
    pub(super) fn plugin_observe(&mut self) {
        // 视图命中区域只对本帧绘制的视图有效。
        self.plugins.views.clear();
        self.clear_painted_native_surfaces();
        let Some(host) = self.plugins.host.clone() else {
            return;
        };
        self.plugin_extensions_observe(&host);
        let open: BTreeMap<PathBuf, String> = self
            .shell
            .tabs()
            .iter()
            .filter_map(|tab| tab.path().map(|p| (p.to_path_buf(), tab.title.clone())))
            .collect();
        let active = self
            .shell
            .active()
            .map(|tab| (tab.path().map(Path::to_path_buf), tab.title.clone()));
        let settings_revision = self.settings.revision();
        self.plugin_sync_document_snapshot();
        host.set_app_context(self.plugin_app_context());
        self.plugin_pump_prompts();
        let saved = self.shell.take_saved_paths();
        let observed = &mut self.plugins.observed;
        if !observed.primed {
            observed.primed = true;
            observed.settings_revision = settings_revision;
        }
        for (path, title) in &open {
            if !observed.open.contains_key(path) {
                host.emit("document.opened", json!({ "path": path, "title": title }));
            }
        }
        for path in observed.open.keys() {
            if !open.contains_key(path) {
                host.emit("document.closed", json!({ "path": path }));
            }
        }
        if active != observed.active {
            if let Some((path, title)) = &active {
                host.emit(
                    "document.activated",
                    json!({ "path": path, "title": title }),
                );
            }
        }
        for path in saved {
            host.emit("document.saved", json!({ "path": path }));
        }
        if settings_revision != observed.settings_revision {
            host.emit("settings.changed", json!({ "revision": settings_revision }));
        }
        observed.open = open;
        observed.active = active;
        observed.settings_revision = settings_revision;
    }

    /// 插件随时可能调用 `mochi.documents.*`（经原生工具读取 AI 宿主快照），而快照原本只在
    /// AI 发送时刷新。当前文档切换、保存状态变化时立即同步，内容编辑最多每秒同步一次；
    /// AI 正在运行时不覆盖它自己的快照。
    fn plugin_sync_document_snapshot(&mut self) {
        if self.ai.run.is_some() {
            return;
        }
        let tab = self.shell.active();
        let key = (
            tab.and_then(|t| t.path().map(Path::to_path_buf)),
            tab.is_some_and(|t| t.dirty()),
            tab.and_then(|t| t.buffer()).map_or(0, |b| b.revision()),
            self.shell.tabs().len(),
        );
        let observed = &self.plugins.observed;
        let Some(previous) = observed.document_key.as_ref() else {
            self.sync_ai_document_snapshot();
            self.plugins.observed.document_key = Some(key);
            self.plugins.observed.document_synced = Some(Instant::now());
            return;
        };
        if *previous == key {
            return;
        }
        let identity_changed = previous.0 != key.0 || previous.1 != key.1 || previous.3 != key.3;
        let throttled = observed
            .document_synced
            .is_some_and(|at| at.elapsed() < DOCUMENT_SYNC_INTERVAL);
        if !identity_changed && throttled {
            return;
        }
        self.sync_ai_document_snapshot();
        self.plugins.observed.document_key = Some(key);
        self.plugins.observed.document_synced = Some(Instant::now());
    }

    /// 文件监视批次 → `file.*` 事件。
    pub(super) fn plugin_file_events(&mut self, events: &[mochi_core::watcher::WatchEvent]) {
        use mochi_core::watcher::WatchChangeType as Kind;
        if !events.is_empty() {
            self.forget_plugin_preview(None);
        }
        let Some(host) = self.plugins.host.as_ref() else {
            return;
        };
        for event in events {
            let directory = matches!(event.kind, Kind::AddDir | Kind::UnlinkDir | Kind::RenameDir);
            let (name, payload) = match event.kind {
                Kind::Add | Kind::AddDir => (
                    "file.created",
                    json!({ "path": event.path, "directory": directory }),
                ),
                Kind::Change => ("file.changed", json!({ "path": event.path })),
                Kind::Unlink | Kind::UnlinkDir => (
                    "file.deleted",
                    json!({ "path": event.path, "directory": directory }),
                ),
                Kind::Rename | Kind::RenameDir => (
                    "file.renamed",
                    json!({ "oldPath": event.old_path, "path": event.path, "directory": directory }),
                ),
            };
            host.emit(name, payload);
        }
    }

    pub(super) fn plugin_emit(&self, name: &str, payload: Value) {
        if let Some(host) = self.plugin_host() {
            host.emit(name, payload);
        }
    }

    /// 运行 `command.willExecute` 拦截器；被插件取消时提示用户并返回 `false`。
    pub(super) fn plugin_command_allowed(&mut self, id: &str, source: &str) -> bool {
        let Some(host) = self.plugin_host().cloned() else {
            return true;
        };
        if !host.has_interceptors("command.willExecute") {
            return true;
        }
        let outcome = host.filter(
            "command.willExecute",
            json!({ "id": id, "args": [], "source": source }),
        );
        match outcome.cancelled {
            Some((plugin, reason)) => {
                let name = self.plugin_display_name(&plugin);
                self.show_global_notice_in(
                    crate::ui::notifications::Category::Automation,
                    format!("{name}：{reason}"),
                );
                false
            }
            None => true,
        }
    }

    /// 执行插件命令（命令面板、快捷键、状态栏、视图）。插件命令异步执行，不阻塞界面。
    pub(super) fn run_plugin_command(&mut self, id: &str, args: Vec<Value>, source: &str) {
        if self.run_plugin_extension_command(id) {
            return;
        }
        let Some(host) = self.plugin_host().cloned() else {
            return;
        };
        if let Err(error) = host.execute_command(id, args, source) {
            self.show_global_error_in(crate::ui::notifications::Category::Automation, error);
        }
    }

    /// 命令面板中的插件命令。
    pub(super) fn plugin_palette_commands(&self) -> Vec<crate::ui::command::ExtraCommand> {
        let mut commands = self.plugin_registered_commands();
        commands.extend(self.plugin_extension_commands());
        commands
    }

    fn plugin_registered_commands(&self) -> Vec<crate::ui::command::ExtraCommand> {
        let Some(host) = self.plugin_host() else {
            return Vec::new();
        };
        host.with_registry(|r| {
            r.commands
                .iter()
                .filter(|c| {
                    r.plugins.get(&c.plugin).is_some_and(|p| {
                        !matches!(
                            p.state,
                            mochi_plugin_host::PluginState::Disabled
                                | mochi_plugin_host::PluginState::Untrusted
                        )
                    })
                })
                // `commandPalette` 菜单项的 when 控制命令是否出现；没有菜单项的命令总是出现。
                .filter(|c| {
                    let entries: Vec<_> = r
                        .menus
                        .iter()
                        .filter(|m| m.location == "commandPalette" && m.command == c.id)
                        .collect();
                    entries.is_empty() || entries.iter().any(|m| r.when(&m.when, &[]))
                })
                .filter(|c| r.command_enabled(&c.id))
                .map(|c| crate::ui::command::ExtraCommand {
                    id: c.id.clone(),
                    title: c.title.clone(),
                    category: if c.category.is_empty() {
                        r.plugins
                            .get(&c.plugin)
                            .map(|p| p.name.clone())
                            .unwrap_or_default()
                    } else {
                        c.category.clone()
                    },
                    description: c.description.clone(),
                })
                .collect()
        })
    }

    /// 插件快捷键。只在墨池没有处理该组合时调用。
    pub(super) fn plugin_keybinding(
        &mut self,
        key: u16,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> bool {
        let Some(host) = self.plugin_host() else {
            return false;
        };
        let binding = host.with_registry(|r| {
            r.keybindings
                .iter()
                .find(|b| {
                    b.chord.key == key
                        && b.chord.ctrl == ctrl
                        && b.chord.shift == shift
                        && b.chord.alt == alt
                        && r.when(&b.when, &[])
                        && r.command_enabled(&b.command)
                })
                .map(|b| (b.command.clone(), b.args.clone()))
        });
        let Some((command, args)) = binding else {
            return false;
        };
        let args = match args {
            Value::Null => Vec::new(),
            Value::Array(items) => items,
            other => vec![other],
        };
        self.run_plugin_command(&command, args, "keybinding");
        true
    }

    /// 插件贡献的界面容器：声明式 v2 插件来自已安装目录，代码插件（v3）的视图来自宿主注册表
    /// （包括开发者目录中的插件）。结果短暂缓存，避免每帧扫描磁盘。
    pub(super) fn plugin_slots(&self) -> Vec<RegisteredSlot> {
        let revision = self.plugin_host().map(|h| h.revision()).unwrap_or(0);
        if let Some((at, cached_revision, slots)) = self.plugins.slots.borrow().as_ref() {
            if *cached_revision == revision && at.elapsed() < SLOT_CACHE_TTL {
                return slots.clone();
            }
        }
        let mut slots: Vec<RegisteredSlot> = self
            .shell
            .workspace()
            .and_then(|ws| {
                mochi_core::plugins::PluginService::new(&ws.root)
                    .registered_slots()
                    .ok()
            })
            .unwrap_or_default();
        if let Some(host) = self.plugin_host() {
            slots.retain(|slot| !slot.plugin.manifest.is_code());
            host.with_registry(|r| {
                for view in &r.views {
                    let Some(plugin) = r.plugins.get(&view.plugin) else {
                        continue;
                    };
                    if matches!(
                        plugin.state,
                        mochi_plugin_host::PluginState::Disabled
                            | mochi_plugin_host::PluginState::Untrusted
                    ) || !r.when(&view.contribution.when, &[])
                    {
                        continue;
                    }
                    slots.push(RegisteredSlot {
                        plugin: Installed {
                            manifest: plugin.manifest.clone(),
                            directory: plugin.directory.clone(),
                            enabled: true,
                        },
                        contribution: SlotContribution {
                            slot: view.contribution.slot.clone(),
                            title: view.contribution.title.clone(),
                            icon: view.contribution.icon.clone(),
                            ui: Some(format!("view:{}", view.contribution.id)),
                        },
                    });
                }
            });
        }
        self.plugins
            .slots
            .replace(Some((Instant::now(), revision, slots.clone())));
        slots
    }

    /// 代码插件视图的 id（`RegisteredSlot` 由 [`Self::plugin_slots`] 生成时带 `view:` 前缀）。
    pub(super) fn slot_view_id(slot: &RegisteredSlot) -> Option<&str> {
        slot.contribution.ui.as_deref()?.strip_prefix("view:")
    }

    /// 绘制插件视图；视图树尚未生成时请求插件渲染并显示占位。
    pub(super) fn paint_plugin_view(&mut self, plugin: &str, view: &str, area: Rect, p: &Palette) {
        let Some(host) = self.plugins.host.clone() else {
            return;
        };
        self.plugins
            .views
            .retain(|v| !(v.plugin == plugin && v.view == view));
        let (tree, state) = host.with_registry(|r| {
            (
                r.views
                    .iter()
                    .find(|v| v.plugin == plugin && v.contribution.id == view)
                    .and_then(|v| v.tree.clone()),
                r.plugins.get(plugin).map(|p| p.state.clone()),
            )
        });
        let message = match (&tree, &state) {
            (_, Some(mochi_plugin_host::PluginState::Failed(e)))
            | (_, Some(mochi_plugin_host::PluginState::Halted(e))) => Some(mochi_i18n::message(
                "app.plugins.view_failed",
                &[("error", e.clone())],
            )),
            (_, Some(mochi_plugin_host::PluginState::Untrusted)) => {
                Some(mochi_i18n::text("app.plugins.view_untrusted").to_owned())
            }
            (None, _) => {
                host.request_view(plugin, view);
                Some(mochi_i18n::text("app.plugins.view_loading").to_owned())
            }
            _ => None,
        };
        if let Some(message) = message {
            self.list.text(
                Rect::new(
                    area.left + 16.0,
                    area.top + 12.0,
                    area.right - 16.0,
                    area.top + 40.0,
                ),
                message,
                TextStyle::Caption,
                p.muted,
            );
            return;
        }
        // 标题栏命令（view/title）画在视图顶部右侧。
        let mut area = area;
        let mut title_hits = Vec::new();
        let actions = self.plugin_view_title_actions(plugin, view);
        if !actions.is_empty() {
            // 按清单顺序从左到右排列，整组靠右。
            let labels: Vec<(String, f32)> = actions
                .iter()
                .map(|(title, _, _)| {
                    let label = crate::ui::text::ellipsize(title, TextStyle::Caption, 120.0);
                    let w = crate::ui::text::measure(&label, TextStyle::Caption) + 20.0;
                    (label, w)
                })
                .collect();
            let total: f32 = labels.iter().map(|(_, w)| w + 6.0).sum::<f32>() - 6.0;
            let mut left = (area.right - total).max(area.left);
            for ((label, w), (_, command, enabled)) in labels.into_iter().zip(actions) {
                let rect = Rect::new(left, area.top, (left + w).min(area.right), area.top + 26.0);
                self.list
                    .rounded_rect(rect, 6.0, p.button_background(false));
                self.list.text_aligned(
                    rect,
                    label,
                    TextStyle::Caption,
                    if enabled { p.foreground } else { p.muted },
                    crate::ui::draw::Align::Center,
                );
                if enabled {
                    title_hits.push((rect, command));
                }
                left = rect.right + 6.0;
            }
            area.top += 34.0;
        }
        let key = (plugin.to_owned(), view.to_owned());
        let scroll = self.plugins.scroll.get(&key).copied().unwrap_or(0.0);
        let state = match host.view_state(plugin, view) {
            Value::Object(map) => map,
            _ => Default::default(),
        };
        let focused = self.plugin_focused_field(plugin, view);
        let fields = self.plugins.view_fields.entry(key.clone()).or_default();
        let mut ui = crate::ui::plugin_view::Interaction {
            state: &state,
            fields,
            focused: focused.as_deref(),
        };
        let painted = crate::ui::plugin_view::paint(
            &mut self.list,
            area,
            tree.as_ref().expect("checked above"),
            scroll,
            p,
            &mut ui,
        );
        let max = (painted.height - area.height()).max(0.0);
        if scroll > max {
            self.plugins.scroll.insert(key, max);
        }
        self.plugins.views.push(PaintedView {
            plugin: plugin.to_owned(),
            view: view.to_owned(),
            area,
            hits: painted.hits,
            fields: painted.fields,
            title_hits,
            height: painted.height,
        });
    }

    /// 插件视图点击；命中返回 `true`。
    pub(super) fn plugin_view_click(&mut self, x: f32, y: f32) -> bool {
        if self.native_surface_click(x, y, false) {
            return true;
        }
        let Some(host) = self.plugins.host.clone() else {
            return false;
        };
        if let Some((command, view)) = self.plugins.views.iter().find_map(|v| {
            v.title_hits
                .iter()
                .find(|(rect, _)| rect.contains(x, y))
                .map(|(_, command)| (command.clone(), v.view.clone()))
        }) {
            self.run_plugin_command(&command, vec![json!({ "view": view })], "view/title");
            return true;
        }
        let Some(view) = self.plugins.views.iter().find(|v| v.area.contains(x, y)) else {
            return false;
        };
        let (plugin, view_id) = (view.plugin.clone(), view.view.clone());
        match crate::ui::plugin_view::hit(&view.hits, x, y).cloned() {
            Some(hit) => self.plugin_view_hit(&host, &plugin, &view_id, hit, x, y),
            None => self.plugin_blur_field(),
        }
        true
    }

    /// 插件视图滚轮；命中返回 `true`。
    pub(super) fn plugin_view_wheel(&mut self, x: f32, y: f32, delta: f32) -> bool {
        if self.native_surface_wheel(x, y, delta) {
            return true;
        }
        let Some(view) = self.plugins.views.iter().find(|v| v.area.contains(x, y)) else {
            return false;
        };
        let key = (view.plugin.clone(), view.view.clone());
        let max = (view.height - view.area.height()).max(0.0);
        let current = self.plugins.scroll.get(&key).copied().unwrap_or(0.0);
        let next = (current - delta).clamp(0.0, max);
        if (next - current).abs() < f32::EPSILON {
            return max > 0.0;
        }
        self.plugins.scroll.insert(key, next);
        self.invalidate_main();
        true
    }

    /// 在内置状态栏控件之间的空白处绘制插件状态栏项。
    pub(super) fn paint_plugin_status(&mut self, area: Rect, p: &Palette) {
        self.plugins.status_hits.clear();
        self.plugins.status_tips.clear();
        self.plugins.status_painted.clear();
        let Some(host) = self.plugin_host() else {
            return;
        };
        let mut items = host.with_registry(|r| {
            r.status
                .iter()
                .filter(|item| r.when(&item.when, &[]))
                .cloned()
                .collect::<Vec<_>>()
        });
        if items.is_empty() {
            return;
        }
        let layout = &self.status_bar.layout;
        let mut occupied: Vec<(f32, f32)> = layout
            .entries
            .iter()
            .map(|(r, _)| *r)
            .chain(
                [
                    layout.resource_rect,
                    layout.counts_rect,
                    layout.script_status_rect,
                    layout.prediction_status_rect,
                ]
                .into_iter()
                .flatten(),
            )
            .filter(|r| r.right > area.left && r.left < area.right)
            .map(|r| (r.left - 12.0, r.right + 12.0))
            .collect();
        let (mut left, mut right) = widest_gap(&mut occupied, area.left + 16.0, area.right - 16.0);
        items.sort_by_key(|item| std::cmp::Reverse(item.priority));
        let mut hits = Vec::new();
        for item in &items {
            let natural = crate::ui::text::measure(&item.text, TextStyle::Caption) + 16.0;
            // 空间不足时截断显示（悬停可看完整文字），连最小宽度都放不下才隐藏。
            let width = natural.min(STATUS_ITEM_MAX_WIDTH).min(right - left);
            if width < STATUS_ITEM_MIN_WIDTH {
                break;
            }
            let rect = match item.alignment {
                Alignment::Left => {
                    let rect = Rect::new(left, area.top, left + width, area.bottom);
                    left += width + 4.0;
                    rect
                }
                Alignment::Right => {
                    let rect = Rect::new(right - width, area.top, right, area.bottom);
                    right -= width + 4.0;
                    rect
                }
            };
            self.list.text_aligned(
                rect,
                crate::ui::text::ellipsize(&item.text, TextStyle::Caption, width - 8.0),
                TextStyle::Caption,
                if item.command.is_some() {
                    p.foreground
                } else {
                    p.muted
                },
                crate::ui::draw::Align::Center,
            );
            if let Some(command) = &item.command {
                hits.push((rect, command.clone()));
            }
            self.plugins
                .status_painted
                .push((item.plugin.clone(), item.id.clone()));
            let tip = if !item.tooltip.is_empty() {
                item.tooltip.clone()
            } else if natural > width {
                item.text.clone()
            } else {
                String::new()
            };
            if !tip.is_empty() {
                self.plugins.status_tips.push((rect, tip));
            }
        }
        self.plugins.status_hits = hits;
    }

    /// 鼠标移动时更新状态栏插件项的悬停；返回是否需要重画。
    pub(super) fn plugin_status_hover(&mut self, x: f32, y: f32) -> bool {
        let hovered = self
            .plugins
            .status_tips
            .iter()
            .position(|(rect, _)| rect.contains(x, y));
        let changed = hovered != self.plugins.status_hover;
        self.plugins.status_hover = hovered;
        changed
    }

    /// 在状态栏之上绘制悬停项的提示。
    pub(super) fn paint_plugin_status_tooltip(&mut self, p: &Palette) {
        if self.overlays.dialog.is_some()
            || self.overlays.menu.is_some()
            || self.overlays.command.is_some()
        {
            return;
        }
        let Some((rect, tip)) = self
            .plugins
            .status_hover
            .and_then(|index| self.plugins.status_tips.get(index))
            .cloned()
        else {
            return;
        };
        crate::ui::status_bar::paint_resource_tooltip(
            &mut self.list,
            self.renderer.viewport(),
            rect,
            &tip,
            p,
        );
    }

    /// 状态栏插件项点击；命中返回 `true`。
    pub(super) fn plugin_status_click(&mut self, x: f32, y: f32) -> bool {
        let Some(command) = self
            .plugins
            .status_hits
            .iter()
            .find(|(rect, _)| rect.contains(x, y))
            .map(|(_, command)| command.clone())
        else {
            return false;
        };
        self.run_plugin_command(&command, Vec::new(), "statusBar");
        true
    }

    /// 发送前运行 `ai.willSendMessage` 拦截器。`Err` 为取消原因（显示在输入框下方）。
    pub(super) fn plugin_filter_ai_message(
        &mut self,
        text: String,
    ) -> std::result::Result<String, String> {
        let Some(host) = self.plugin_host().cloned() else {
            return Ok(text);
        };
        if !host.has_interceptors("ai.willSendMessage") {
            return Ok(text);
        }
        let session = self.ai.panel.active.as_ref().map(|s| s.id.clone());
        let outcome = host.filter(
            "ai.willSendMessage",
            json!({ "text": text, "sessionId": session }),
        );
        if let Some((plugin, reason)) = outcome.cancelled {
            return Err(format!("{}：{}", self.plugin_display_name(&plugin), reason));
        }
        Ok(outcome
            .payload
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or(text))
    }
}

impl App {
    /// 设置页显示的运行状态；第二项表示代码插件尚未获得本机信任。
    pub(super) fn plugin_state_label(&self, id: &str) -> Option<(String, bool)> {
        use mochi_plugin_host::PluginState as S;
        let state = self.plugin_host()?.with_registry(|r| r.state(id))?;
        let untrusted = state == S::Untrusted;
        let text = match state {
            S::Inactive => mochi_i18n::text("app.plugins.state_inactive").to_owned(),
            S::Activating => mochi_i18n::text("app.plugins.state_activating").to_owned(),
            S::Active => mochi_i18n::text("app.plugins.state_active").to_owned(),
            S::Failed(e) => mochi_i18n::message("app.plugins.state_failed", &[("error", e)]),
            S::Halted(e) => mochi_i18n::message("app.plugins.state_halted", &[("error", e)]),
            S::Untrusted => mochi_i18n::text("app.plugins.state_untrusted").to_owned(),
            S::Disabled => mochi_i18n::text("app.plugins.disabled").to_owned(),
            S::Declarative => mochi_i18n::text("app.plugins.state_declarative").to_owned(),
        };
        Some((text, untrusted))
    }

    /// 代码插件在当前工作区是否仍处于“需要信任”状态（即便 `enabled == false` 也视为待信任）。
    pub(super) fn is_plugin_untrusted(&self, plugin: &Installed) -> bool {
        if !plugin.manifest.is_code() {
            return false;
        }
        let id = &plugin.manifest.id;
        let Some(host) = self.plugin_host() else {
            return false;
        };
        host.with_registry(|r| {
            let Some(registered) = r.plugins.get(id) else {
                return false;
            };
            if registered.state == mochi_plugin_host::PluginState::Untrusted {
                return true;
            }
            if registered.state == mochi_plugin_host::PluginState::Disabled {
                let dev_paths = trust::development_paths(&self.settings);
                let is_dev = dev_paths.iter().any(|p| p == &registered.directory);
                return !is_dev
                    && !trust::is_trusted(
                        &self.settings,
                        host.root(),
                        id,
                        &registered.fingerprint,
                    );
            }
            false
        })
    }

    /// 用户确认信任代码插件的当前内容（内容指纹变化后需要重新确认）。
    pub(super) fn trust_plugin(&mut self, id: &str) {
        let Some(host) = self.plugin_host().cloned() else {
            return;
        };
        let Some(fingerprint) =
            host.with_registry(|r| r.plugins.get(id).map(|p| p.fingerprint.clone()))
        else {
            return;
        };
        let service = mochi_core::plugins::PluginService::new(host.root());
        if let Ok(plugins) = service.list() {
            if plugins.iter().any(|p| p.manifest.id == id && !p.enabled) {
                let _ = service.set_enabled(id, true);
            }
        }
        trust::trust(&self.settings, host.root(), id, &fingerprint);
        let _ = self.settings.flush();
        host.reload_all();
        self.plugins.slots.replace(None);
    }

    /// 撤销本机对插件的信任（卸载时调用；重新安装需要再次确认）。
    pub(super) fn revoke_plugin_trust(&mut self, id: &str) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        trust::revoke(&self.settings, &root, id);
    }

    /// 安装、卸载、启用或禁用插件之后重新扫描。
    pub(super) fn reload_plugins(&mut self) {
        if let Some(host) = self.plugin_host() {
            host.reload_all();
        }
        self.plugins.slots.replace(None);
    }
}

impl App {
    pub(super) fn plugins_slots_dirty(&self) {
        self.plugins.slots.replace(None);
    }
}

impl App {
    pub(super) fn plugins_clear_sidebar_hits(&mut self) {
        self.plugins.sidebar_hits.clear();
    }

    pub(super) fn plugins_add_sidebar_hit(&mut self, rect: Rect, plugin: &str, view: &str) {
        self.plugins
            .sidebar_hits
            .push((rect, plugin.to_owned(), view.to_owned()));
    }

    /// 文件栏底部的插件入口：在右侧栏中打开对应视图。
    pub(super) fn plugin_sidebar_click(&mut self, x: f32, y: f32) -> bool {
        let Some((plugin, view)) = self
            .plugins
            .sidebar_hits
            .iter()
            .find(|(rect, _, _)| rect.contains(x, y))
            .map(|(_, plugin, view)| (plugin.clone(), view.clone()))
        else {
            return false;
        };
        if let Some(host) = self.plugins.host.clone() {
            self.open_plugin_view(&host, &plugin, &view);
        }
        true
    }
}

/// 内置状态栏控件之间最宽的空隙 `(left, right)`；插件项只画在这里，不与内置控件重叠。
fn widest_gap(occupied: &mut [(f32, f32)], start: f32, end: f32) -> (f32, f32) {
    occupied.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best = (start, start);
    let mut cursor = start;
    for &(left, right) in occupied.iter() {
        if left > cursor && left.min(end) - cursor > best.1 - best.0 {
            best = (cursor, left.min(end));
        }
        cursor = cursor.max(right);
    }
    if end - cursor > best.1 - best.0 {
        best = (cursor, end);
    }
    best
}

#[cfg(test)]
mod status_gap_tests {
    #[test]
    fn widest_gap_skips_builtin_controls_wherever_they_are() {
        let mut occupied = vec![
            (450.0, 600.0),
            (0.0, 120.0),
            (110.0, 200.0),
            (900.0, 1000.0),
        ];
        assert_eq!(
            super::widest_gap(&mut occupied, 10.0, 990.0),
            (600.0, 900.0)
        );
        assert_eq!(super::widest_gap(&mut [], 10.0, 990.0), (10.0, 990.0));
        let mut full = vec![(0.0, 1000.0)];
        let (l, r) = super::widest_gap(&mut full, 10.0, 990.0);
        assert!(r - l <= 0.0);
    }
}

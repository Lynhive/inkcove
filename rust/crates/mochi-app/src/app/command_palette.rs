//! 管理命令面板的开关、选择和执行，并提供常用页面入口。
use super::*;

impl App {
    /// 当前标签是不是一个文件（渲染视图或源码模式）。
    pub(super) fn file_open(&self) -> bool {
        matches!(self.content(), MainContent::Document | MainContent::Source)
            && self.shell.active().and_then(|t| t.buffer()).is_some()
    }

    pub(super) fn base_viewer_open(&self) -> bool {
        matches!(self.viewer_tab(), Some((_, viewer::Content::Base(_))))
    }

    /// 打开（已开着同一模式则关掉；开着另一模式则切过去）。
    pub(super) fn toggle_command(&mut self, mode: command::Mode) {
        self.sync_input_scopes();
        if self.overlays.command.as_ref().map(|c| c.mode) == Some(mode) {
            self.close_command();
            return;
        }
        let mut state = command::State::new(mode);
        if mode == command::Mode::Files {
            self.prepare_quick_open(&mut state);
        } else {
            state.extra = self.plugin_palette_commands();
        }
        self.overlays.command = Some(state);
        self.focus = Focus::Command;
    }

    pub(super) fn close_command(&mut self) {
        self.sync_input_scopes();
        self.overlays.command = None;
        if self.focus == Focus::Command {
            self.focus = Focus::Main;
        }
        self.sync_input_scopes();
    }

    /// 执行选中项（Enter / 点击）。先关闭面板再执行，防止后续动作打开其他覆盖层时产生冲突。
    pub(super) fn run_command_selection(&mut self, index: usize) {
        self.run_command_selection_with_mode(index, quick_open::OpenMode::Default);
    }

    fn run_command_selection_with_mode(&mut self, index: usize, mode: quick_open::OpenMode) {
        let Some(c) = self.overlays.command.as_ref() else {
            return;
        };
        match c.mode {
            command::Mode::Commands => {
                let selected = command::filter_all(c.query.text(), &c.extra)
                    .get(index)
                    .copied();
                let plugin = selected
                    .and_then(|i| c.extra_command(i))
                    .map(|extra| extra.id.clone());
                let action = selected
                    .filter(|i| *i < command::COMMANDS.len())
                    .map(|i| command::COMMANDS[i].action);
                self.close_command();
                if let Some(id) = plugin {
                    self.run_plugin_command(&id, Vec::new(), "palette");
                } else if let Some(a) = action {
                    self.run_command_action(a);
                }
            }
            command::Mode::Files => {
                self.run_quick_open_selection(index, mode);
            }
        }
    }

    /// 执行命令面板动作：先经过插件的 `command.willExecute` 拦截器，执行后广播 `command.executed`。
    pub(super) fn run_command_action(&mut self, action: CommandAction) {
        let id = super::plugin_runtime::builtin_command_id(action);
        if !self.plugin_command_allowed(id, "palette") {
            return;
        }
        self.run_command_action_unhooked(action);
        self.plugin_emit(
            "command.executed",
            serde_json::json!({ "id": id, "source": "palette" }),
        );
    }

    pub(super) fn sync_quick_open_prefix(&mut self) {
        let Some(mode) = self.overlays.command.as_ref().map(|c| c.mode) else {
            return;
        };
        if mode != command::Mode::Files {
            return;
        }
        let query = self
            .overlays
            .command
            .as_ref()
            .map(|c| c.query.text().trim().to_string())
            .unwrap_or_default();
        if query == ">" {
            let extra = self.plugin_palette_commands();
            if let Some(c) = self.overlays.command.as_mut() {
                c.mode = command::Mode::Commands;
                c.query = crate::ui::widgets::TextField::new("");
                c.extra = extra;
                c.query_changed();
            }
            return;
        }
        if query.starts_with('@') {
            let files: Vec<command::FlatFile> = self
                .doc
                .headings()
                .iter()
                .map(|h| command::FlatFile {
                    path: PathBuf::from(format!("#heading-y:{}", h.y)),
                    name: format!("@{} {}", "#".repeat(h.level as usize), h.text),
                    relative: "当前文档标题".into(),
                    is_link: false,
                    aliases: vec![format!("@{}", h.text)],
                })
                .collect();
            if let Some(c) = self.overlays.command.as_mut() {
                c.files = files;
                c.query_changed();
            }
            return;
        }
        if query.starts_with('#') {
            if let Some(root) = self.shell.workspace().map(|w| w.root.clone()) {
                let tag = query.to_lowercase();
                let mut tagged = Vec::new();
                for file in self.quick_open_inventory(&root) {
                    if let Ok(body) = std::fs::read_to_string(&file.path) {
                        if body.to_lowercase().contains(&tag) {
                            let mut entry = file;
                            entry.aliases.push(query.clone());
                            tagged.push(entry);
                        }
                    }
                    if tagged.len() >= 100 {
                        break;
                    }
                }
                if let Some(c) = self.overlays.command.as_mut() {
                    c.files = tagged;
                    c.query_changed();
                }
            }
            return;
        }
        let needs_restore = self.overlays.command.as_ref().is_some_and(|c| {
            c.files
                .first()
                .is_some_and(|f| f.path.to_string_lossy().starts_with("#heading-y:"))
        });
        if needs_restore {
            if let Some(root) = self.shell.workspace().map(|w| w.root.clone()) {
                let files = self.quick_open_inventory(&root);
                if let Some(c) = self.overlays.command.as_mut() {
                    c.files = files;
                    c.query_changed();
                }
            }
        }
    }

    /// 执行命令面板动作，将文件、面板和编辑器操作分派给对应处理入口。
    pub(super) fn run_command_action_unhooked(&mut self, action: CommandAction) {
        if let Some(pack) = action.required_pack() {
            if !self.has_pack(pack) {
                self.notify_pack_required(pack);
                return;
            }
        }
        match action {
            CommandAction::NewFile => {
                if let Some(root) = self.shell.tree_root() {
                    self.open_template_picker(root);
                }
            }
            CommandAction::NewFolder => {
                if let Some(root) = self.shell.tree_root() {
                    self.open_create_dialog(root, true);
                }
            }
            CommandAction::NewLinkFile => {
                if let Some(root) = self.shell.tree_root() {
                    self.open_link_dialog(root);
                }
            }
            CommandAction::NewBase => {
                if let Some(root) = self.shell.tree_root() {
                    self.open_base_dialog(root);
                }
            }
            CommandAction::ToggleSidebar => {
                self.state.sidebar_visible = !self.state.sidebar_visible;
                self.invalidate_main();
            }
            CommandAction::ToggleSourceMode => self.toggle_source_mode(),
            CommandAction::QuickOpen => self.toggle_command(command::Mode::Files),
            CommandAction::GlobalSearch => self.open_search(),
            CommandAction::ToggleAiPanel => self.toggle_ai_panel(),
            CommandAction::VersionHistory => {
                self.state.ai_panel_open = true;
                self.set_right_panel(RightPanel::VersionHistory);
                self.invalidate_main();
            }
            CommandAction::Settings => self.open_settings("general"),
            CommandAction::SplitRight => {
                self.split_workspace(
                    crate::workspace_layout::SplitDirection::Right,
                    self.workspace_current_tab(),
                );
            }
            CommandAction::SplitDown => {
                self.split_workspace(
                    crate::workspace_layout::SplitDirection::Down,
                    self.workspace_current_tab(),
                );
            }
            CommandAction::PaneAi => self.split_workspace_ai(),
            CommandAction::NextPane => {
                self.focus_next_workspace_pane(false);
            }
            CommandAction::CloseSplit => {
                self.close_split_view();
            }
            CommandAction::GoHome => {
                self.state.view = WorkspaceView::Home;
                self.reload_home_dashboard();
            }
            CommandAction::GoSchedule => {
                self.state.view = WorkspaceView::Schedule;
                self.reload_schedule();
            }
            CommandAction::GoPomodoro => {
                self.state.ai_panel_open = true;
                self.set_right_panel(RightPanel::Pomodoro);
                self.invalidate_main();
            }
            CommandAction::GoInbox => {
                self.state.view = WorkspaceView::Inbox;
            }
            CommandAction::GoGraph => {
                self.open_workspace_graph(false);
            }
            CommandAction::GoTemplates => {
                self.open_auxiliary_page(WorkspaceView::Templates);
            }
            CommandAction::GoWorkflows => {
                self.workflows_open();
            }
            CommandAction::ToggleTheme => {
                let mode = if self.state.dark { "light" } else { "dark" };
                self.persist_chrome_setting(
                    "appearance.themeMode",
                    SettingValue::Text(mode.into()),
                );
                self.apply_setting_side_effects("appearance.themeMode");
            }
            CommandAction::ExportPdf => {
                if let Some(path) = self.active_file_path() {
                    self.overlays.export_form =
                        Some(crate::ui::export_dialog::State::new(path, "pdf".into()));
                    self.focus = Focus::Dialog;
                }
            }
            CommandAction::ExportShareCard => {
                if let Some(path) = self.active_file_path() {
                    self.overlays.export_form = Some(crate::ui::export_dialog::State::new(
                        path,
                        "share-card".into(),
                    ));
                    self.focus = Focus::Dialog;
                }
            }
            CommandAction::ImportExternalFiles => {
                if let Some(sources) = platform::pick_import_files(HWND(self.hwnd_raw as *mut _)) {
                    if !sources.is_empty() {
                        self.open_global_import(sources);
                    }
                }
            }
        }
    }

    pub(super) fn on_command_click(&mut self, x: f32, y: f32) {
        match self.overlays.command_layout.hit(x, y) {
            command::Hit::Backdrop => self.close_command(),
            command::Hit::Row(i) => {
                use windows::Win32::UI::Input::KeyboardAndMouse::{
                    GetKeyState, VK_CONTROL, VK_SHIFT,
                };
                // SAFETY: GetKeyState 仅读取当前线程消息队列的虚拟键状态，无内存安全前提。
                let (shift, ctrl) = unsafe {
                    (
                        GetKeyState(VK_SHIFT.0 as i32) < 0,
                        GetKeyState(VK_CONTROL.0 as i32) < 0,
                    )
                };
                self.run_command_selection_with_mode(
                    i,
                    quick_open::OpenMode::from_modifiers(shift, ctrl),
                );
            }
            command::Hit::Input => {
                let left = self.overlays.command_layout.input.left + 12.0;
                if let Some(c) = self.overlays.command.as_mut() {
                    c.query.click(x - left, false);
                }
            }
            command::Hit::Inside => {}
        }
    }

    /// 命令面板的按键：上下、Enter、Esc 由面板处理，其余交给输入框。
    pub(super) fn on_command_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP};
        let Some(c) = self.overlays.command.as_mut() else {
            return false;
        };
        match key {
            k if k == VK_ESCAPE.0 => {
                self.close_command();
                true
            }
            k if k == VK_RETURN.0 => {
                let i = c.selected;
                self.run_command_selection_with_mode(
                    i,
                    quick_open::OpenMode::from_modifiers(shift, ctrl),
                );
                true
            }
            k if k == VK_DOWN.0 || k == VK_UP.0 => {
                c.move_selection(if k == VK_DOWN.0 { 1 } else { -1 });
                self.scroll_command_selection_into_view();
                true
            }
            _ => match c.query.key(key, shift, ctrl) {
                FieldKey::Edited => {
                    c.query_changed();
                    true
                }
                FieldKey::Ignored => false,
                _ => true,
            },
        }
    }

    /// `scrollIntoView({ block: 'nearest' })`。
    pub(super) fn scroll_command_selection_into_view(&mut self) {
        let Some(c) = self.overlays.command.as_mut() else {
            return;
        };
        let lay = &self.overlays.command_layout;
        let Some(r) = lay.item_rect(c.selected) else {
            return;
        };
        // 行矩形带着当前滚动偏移；换算成内容坐标
        let top = r.top - lay.list.top + c.scroll;
        let bottom = r.bottom - lay.list.top + c.scroll;
        let view_h = lay.list.height();
        if top < c.scroll {
            c.scroll = top;
        } else if bottom > c.scroll + view_h {
            c.scroll = bottom - view_h;
        }
        c.scroll = c.scroll.max(0.0);
    }
}

//! 代码插件生命周期的应用层集成测试。通过界面点击和直接调用 App 方法覆盖安装、信任、命令、视图、禁用和卸载。
//! 设置 `MOCHI_PLUGIN_SNAPSHOTS` 可将绘制帧保存为 PNG。
use super::plugin_runtime::PaintedView;
use super::*;
use mochi_plugin_host::PluginState;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const EXAMPLES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../plugins/examples");

struct Harness {
    app: App,
    root: PathBuf,
    shots: Option<PathBuf>,
    _snapshot: crate::gfx::Snapshot,
    _root_dir: tempfile::TempDir,
}

impl Harness {
    fn new(tag: &str) -> Self {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::Builder::new()
            .prefix(&format!("mochi-plugin-app-{tag}-"))
            .tempdir()
            .unwrap();
        let root = root_dir.path().to_path_buf();
        std::fs::create_dir_all(root.join(".mochi")).unwrap();
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        let snapshot = app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.setup_ai(HWND::default(), &root);
        let shots = std::env::var_os("MOCHI_PLUGIN_SNAPSHOTS").map(PathBuf::from);
        Self {
            app,
            root,
            shots,
            _snapshot: snapshot,
            _root_dir: root_dir,
        }
    }

    /// 用设置页同一条路径（打包 ZIP → 安装）安装示例插件。
    fn install_example(&self, name: &str) -> String {
        let dir = Path::new(EXAMPLES).join(name);
        let service = mochi_core::plugins::PluginService::new(&self.root);
        let zip = self.root.join(format!("{name}.zip"));
        service.package_dir(&dir, &zip).unwrap();
        service.install_zip(&zip).unwrap().manifest.id
    }

    fn host(&self) -> mochi_plugin_host::PluginHost {
        self.app.plugin_host().cloned().expect("plugin host")
    }

    fn state(&self, id: &str) -> Option<PluginState> {
        self.host().with_registry(|r| r.state(id))
    }

    fn frame(&mut self, name: &str) {
        self.app.poll_plugins();
        self.app.paint(HWND::default()).unwrap();
        if let Some(dir) = &self.shots {
            std::fs::create_dir_all(dir).unwrap();
            self.app
                .renderer
                .save_snapshot(&self._snapshot, &dir.join(format!("plugin-{name}.png")))
                .unwrap();
        }
    }

    /// 像消息循环一样处理插件请求并重绘，直到条件成立。
    fn wait(&mut self, what: &str, mut done: impl FnMut(&mut App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.app.poll_plugins();
            self.app.paint(HWND::default()).unwrap();
            if done(&mut self.app) {
                return;
            }
            if Instant::now() > deadline {
                self.frame("timeout");
                eprintln!(
                    "view={:?} right_panel={:?} ai_panel_open={} plugin_selected_right_panel={:?} painted={:?}",
                    self.app.state.view,
                    self.app.state.right_panel,
                    self.app.state.ai_panel_open,
                    self.app.plugins.selected_right_panel(),
                    self.app.plugins.views.iter().map(|v| format!("{}:{}", v.plugin, v.view)).collect::<Vec<_>>(),
                );
                let logs: Vec<String> = self
                    .app
                    .plugin_host()
                    .map(|h| {
                        h.plugins()
                            .iter()
                            .flat_map(|p| {
                                h.logs(&p.id)
                                    .into_iter()
                                    .map(|l| format!("{}: {}", p.id, l.text))
                                    .collect::<Vec<_>>()
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let status: Vec<String> = self
                    .app
                    .plugin_host()
                    .map(|h| h.with_registry(|r| r.status.iter().map(|s| s.text.clone()).collect()))
                    .unwrap_or_default();
                panic!("timed out waiting for {what}; status: {status:?}; logs: {logs:#?}");
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    fn wait_state(&mut self, id: &str, what: &str, accept: impl Fn(&PluginState) -> bool) {
        let id = id.to_owned();
        self.wait(what, |app| {
            app.plugin_host()
                .and_then(|h| h.with_registry(|r| r.state(&id)))
                .is_some_and(|s| accept(&s))
        });
    }

    /// 从本帧绘制的真实控件范围点击，不再复制设置页坐标。
    fn click_row_button(&mut self, id: &str, kind: &str) {
        use super::plugin_settings::Action;
        self.app.paint(HWND::default()).unwrap();
        let action = match kind {
            TRUST => Action::Trust(id.into()),
            OPEN => Action::Open(id.into()),
            ENABLE => Action::Toggle(id.into()),
            _ => Action::Manage(id.into()),
        };
        let rect = self
            .app
            .plugins
            .manage
            .settings
            .button_rect(&action)
            .unwrap_or_else(|| panic!("{id} has no {kind} control"));
        self.app.on_settings_content_click(
            (rect.left + rect.right) * 0.5,
            (rect.top + rect.bottom) * 0.5,
        );
        if kind == UNINSTALL {
            let action = self.app.overlays.menu.as_ref().unwrap().items.iter()
                .find(|item| matches!(&item.action, MenuAction::PluginManage(plugin, command) if plugin == id && command == "settings:uninstall"))
                .unwrap().action.clone();
            self.app.overlays.menu = None;
            self.app.run_menu_action(action);
            assert!(
                mochi_core::plugins::PluginService::new(&self.root)
                    .list()
                    .unwrap()
                    .iter()
                    .any(|p| p.manifest.id == id),
                "uninstall must wait for confirmation"
            );
            let confirm = self
                .app
                .overlays
                .dialog
                .as_ref()
                .unwrap()
                .buttons
                .last()
                .unwrap()
                .action
                .clone();
            self.app.overlays.dialog = None;
            self.app.run_dialog_action(confirm);
        }
    }

    fn slot_views(&self) -> Vec<String> {
        self.app
            .plugin_slots()
            .iter()
            .filter_map(|s| App::slot_view_id(s).map(|v| format!("{}:{v}", s.plugin.manifest.id)))
            .collect()
    }
}

#[test]
fn dropping_plugin_app_releases_runtime_services_and_workspace() {
    let mut harness = Harness::new("release");
    harness.app.ensure_plugin_host();
    let host = harness.app.plugin_host().unwrap().downgrade();
    let index = Arc::downgrade(&harness.app.shell.workspace().unwrap().index);
    let root = harness.root.clone();
    drop(harness);
    assert!(
        host.upgrade().is_none(),
        "plugin host retained runtime services"
    );
    assert!(index.upgrade().is_none(), "workspace index remained open");
    assert!(
        !root.exists(),
        "temporary workspace was not removed: {}",
        root.display()
    );
}

const TRUST: &str = "trust";
const MANAGE: &str = "manage";
const OPEN: &str = "open";
const ENABLE: &str = "toggle";
const UNINSTALL: &str = "uninstall";

#[test]
fn code_plugin_lifecycle_in_the_running_app() {
    let mut h = Harness::new("lifecycle");
    let board = h.install_example("reading-board");
    let words = h.install_example("word-count");
    h.app.ensure_plugin_host();

    // 1. 刚安装：需要信任，不运行代码、不贡献界面。
    h.wait_state(&board, "untrusted reading board", |s| {
        *s == PluginState::Untrusted
    });
    h.wait_state(&words, "untrusted word count", |s| {
        *s == PluginState::Untrusted
    });
    assert!(
        h.slot_views().is_empty(),
        "untrusted views leaked: {:?}",
        h.slot_views()
    );
    assert!(h.app.plugin_palette_commands().is_empty());
    assert!(h.host().with_registry(|r| r.status.is_empty()));
    assert!(h
        .app
        .plugin_state_label(&board)
        .is_some_and(|(_, untrusted)| untrusted));

    h.app.open_settings("plugins");
    h.frame("settings-untrusted");

    // 2. 通过设置页的“信任”按钮信任两个插件。
    h.click_row_button(&board, TRUST);
    h.wait_state(&board, "trusted reading board", |s| {
        matches!(s, PluginState::Inactive | PluginState::Active)
    });
    h.click_row_button(&words, TRUST);
    h.wait_state(&words, "word count activated on startup", |s| {
        *s == PluginState::Active
    });
    // 信任写入本机设置：同一内容在宿主重启后仍被信任。
    assert!(h
        .app
        .settings
        .get(mochi_plugin_host::trust::TRUST_KEY)
        .is_some_and(|map| map.contains(&board)));
    h.frame("settings-trusted");

    // 2b. “管理”菜单：逐项撤销权限立即作用于运行中的宿主，恢复后再次生效。
    h.click_row_button(&board, MANAGE);
    assert!(h.app.overlays.menu.is_some(), "manage menu opens");
    h.frame("settings-manage");
    h.app.overlays.menu = None;
    h.app.run_plugin_manage(&board, "perm:plugin-storage");
    assert!(h.host().with_registry(|r| r.plugins[&board]
        .revoked
        .contains(&"plugin-storage".to_owned())));
    h.app.run_plugin_manage(&board, "perm:plugin-storage");
    assert!(h
        .host()
        .with_registry(|r| r.plugins[&board].revoked.is_empty()));
    assert!(h.slot_views().contains(&format!("{board}:board")));
    assert!(h.slot_views().contains(&format!("{board}:overview")));
    assert!(h
        .app
        .plugin_palette_commands()
        .iter()
        .any(|c| c.id == "example.reading-board.addActive"));
    h.app.close_settings();

    // 3. 打开文档 → 状态栏字数。
    let note = h.root.join("知识库/阅读笔记.md");
    std::fs::create_dir_all(note.parent().unwrap()).unwrap();
    std::fs::write(&note, "# 阅读笔记\n\n今天读了三章。\n\n第二段。\n").unwrap();
    h.app.open_file_from_ui(&note);
    assert_eq!(
        h.app.shell.active().and_then(|t| t.path()),
        Some(note.as_path())
    );
    h.app.state.view = WorkspaceView::Editor;
    h.app.sync_state();
    // 打开文档会广播 document.activated；插件经原生工具读取正文并更新状态栏。
    h.wait("word count shows real counts", |app| {
        app.plugin_host().is_some_and(|h| {
            h.with_registry(|r| {
                r.status
                    .iter()
                    .any(|s| s.plugin == "example.word-count" && s.text.contains("字 ·"))
            })
        })
    });
    h.wait("word count drawn in the status bar", |app| {
        app.plugins
            .status_painted
            .iter()
            .any(|(plugin, _)| plugin == "example.word-count")
    });
    h.frame("status-bar");
    // 位置稳定：后续每一帧均应持续绘制出来。
    for _ in 0..3 {
        h.frame("status-bar");
        assert!(h
            .app
            .plugins
            .status_painted
            .iter()
            .any(|(plugin, _)| plugin == "example.word-count"));
    }

    // 4. 命令：加入当前文档并打开右侧栏视图。
    h.app
        .run_plugin_command("example.reading-board.addActive", Vec::new(), "palette");
    h.app
        .run_plugin_command("example.reading-board.open", Vec::new(), "palette");
    let board_id = board.clone();
    h.wait("board view painted with one item", |app| {
        app.plugins.views.iter().any(|v| {
            v.plugin == board_id
                && v.view == "board"
                && v.hits.iter().any(|hit| hit.action == "toggle")
        })
    });
    assert_eq!(h.app.state.right_panel, RightPanel::Plugin);
    h.frame("board");

    // 5. 点击列表项 → 插件更新存储并重新渲染。
    let toggle = h
        .app
        .plugins
        .views
        .iter()
        .find(|v| v.plugin == board && v.view == "board")
        .and_then(|v| v.hits.iter().find(|hit| hit.action == "toggle"))
        .map(|hit| hit.rect)
        .unwrap();
    assert!(h.app.plugin_view_click(
        (toggle.left + toggle.right) / 2.0,
        (toggle.top + toggle.bottom) / 2.0
    ));
    let board_id = board.clone();
    h.wait("board re-rendered after toggle", |app| {
        app.plugin_host().is_some_and(|h| {
            h.with_registry(|r| {
                r.views
                    .iter()
                    .find(|v| v.plugin == board_id && v.contribution.id == "board")
                    .and_then(|v| v.tree.as_ref())
                    .is_some_and(|tree| tree.to_string().contains("已读 1 / 1"))
            })
        })
    });
    h.frame("board-toggled");

    // 6. 导航页视图。
    let host = h.host();
    h.app.open_plugin_view(&host, &board, "overview");
    assert_eq!(h.app.state.view, WorkspaceView::Plugin);
    let board_id = board.clone();
    h.wait("overview painted", |app| {
        app.plugins
            .views
            .iter()
            .any(|v| v.plugin == board_id && v.view == "overview")
    });
    h.frame("overview");
    h.app.state.view = WorkspaceView::Editor;

    // 7. 设置页“打开”：代码插件打开第一个视图并关闭设置。
    h.app.state.right_panel = RightPanel::Outline;
    h.app.open_settings("plugins");
    h.frame("settings-trusted-again");
    h.click_row_button(&board, OPEN);
    assert!(h.app.overlays.settings_overlay.is_none());
    assert_eq!(h.app.state.right_panel, RightPanel::Plugin);

    // 8. 禁用：贡献立刻消失，命令不可执行，右侧栏回退。
    h.app.open_settings("plugins");
    h.frame("settings-before-disable");
    h.click_row_button(&board, ENABLE);
    h.wait_state(&board, "disabled reading board", |s| {
        *s == PluginState::Disabled
    });
    assert!(!h.slot_views().iter().any(|v| v.starts_with(&board)));
    assert!(!h
        .app
        .plugin_palette_commands()
        .iter()
        .any(|c| c.id.starts_with("example.reading-board")));
    assert!(h
        .host()
        .execute_command_wait("example.reading-board.open", Vec::new(), "palette")
        .is_err());
    // 字数插件不受影响，仍在运行。
    h.wait_state(&words, "word count still active", |s| {
        *s == PluginState::Active
    });

    h.app.close_settings();
    h.frame("disabled");
    assert_ne!(h.app.state.right_panel, RightPanel::Plugin);
    h.app.open_settings("plugins");

    // 9. 卸载：目录删除，注册表中不再存在。
    let directory = h
        .host()
        .with_registry(|r| r.plugins[&board].directory.clone());
    h.click_row_button(&board, UNINSTALL);
    let board_id = board.clone();
    h.wait("reading board removed", |app| {
        app.plugin_host()
            .is_some_and(|h| h.with_registry(|r| !r.plugins.contains_key(&board_id)))
    });
    assert!(!directory.exists());
    // 卸载同时撤销信任：重新安装同一内容需要再次确认。
    assert!(!h
        .app
        .settings
        .get(mochi_plugin_host::trust::TRUST_KEY)
        .is_some_and(|map| map.contains(&board)));
    h.frame("settings-uninstalled");

    // 10. 内容变化撤销信任：修改代码后重新扫描，插件回到“需要信任”，状态栏项被移除。
    let main = h
        .host()
        .with_registry(|r| r.plugins[&words].directory.join("main.js"));
    let mut code = std::fs::read_to_string(&main).unwrap();
    code.push_str("\n// tampered\n");
    std::fs::write(&main, code).unwrap();
    h.app.reload_plugins();
    h.wait_state(&words, "tampered plugin requires trust again", |s| {
        *s == PluginState::Untrusted
    });
    assert!(h.host().with_registry(|r| r.status.is_empty()));
    h.frame("settings-tampered");
}

impl Harness {
    fn painted(&self, plugin: &str, view: &str) -> Option<&PaintedView> {
        self.app
            .plugins
            .views
            .iter()
            .find(|v| v.plugin == plugin && v.view == view)
    }

    fn view_hit(
        &self,
        plugin: &str,
        view: &str,
        accept: impl Fn(&crate::ui::plugin_view::Hit) -> bool,
    ) -> Option<Rect> {
        self.painted(plugin, view)
            .and_then(|v| v.hits.iter().find(|h| accept(h)))
            .map(|h| h.rect)
    }

    /// 通过真实的点击路径点视图中的控件。
    fn click_rect(&mut self, rect: Rect) {
        self.app.on_click(
            (rect.left + rect.right) / 2.0,
            (rect.top + rect.bottom) / 2.0,
        );
    }

    fn tasks(&self, id: &str) -> Value {
        mochi_plugin_host::storage::Storage::new(&self.root, id)
            .get("tasks")
            .unwrap()
    }
}

#[test]
fn view_controls_menus_context_and_prompts_in_the_running_app() {
    use crate::ui::plugin_view::HitKind;
    let mut h = Harness::new("controls");
    let id = h.install_example("task-board");
    h.app.ensure_plugin_host();
    h.wait_state(&id, "untrusted task board", |s| {
        *s == PluginState::Untrusted
    });
    h.app.open_settings("plugins");
    h.click_row_button(&id, TRUST);
    h.wait_state(&id, "task board active", |s| *s == PluginState::Active);
    h.app.close_settings();

    // 1. 应用上下文键随界面同步；enablement / commandPalette when 控制命令面板。
    let note = h.root.join("周报.md");
    std::fs::write(&note, "# 周报\n").unwrap();
    h.app.open_file_from_ui(&note);
    h.app.state.view = WorkspaceView::Editor;
    h.app.sync_state();
    h.wait("context synced", |app| {
        app.plugin_host()
            .is_some_and(|h| h.when("editorOpen && resourceExtname == .md && workspaceOpen", &[]))
    });
    let palette: Vec<String> = h
        .app
        .plugin_palette_commands()
        .into_iter()
        .map(|c| c.id)
        .collect();
    assert!(palette.contains(&"example.task-board.open".to_owned()));
    assert!(palette.contains(&"example.task-board.quickAdd".to_owned()));
    // when: false 隐藏；enablement（doneCount > 0）不成立也隐藏。
    for hidden in ["addFile", "refresh", "clearDone"] {
        assert!(
            !palette.contains(&format!("example.task-board.{hidden}")),
            "{hidden} should be hidden: {palette:?}"
        );
    }

    // 2. 编辑器右键菜单与文件栏右键菜单（when 中使用菜单目标键）。
    let mut items = Vec::new();
    h.app.append_plugin_menu(&mut items, "editor/context", None);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "示例：为此文件创建任务");
    assert!(items[0].separator_before && !items[0].disabled);
    let MenuAction::PluginCommand(command, args) = &items[0].action else {
        panic!("{:?}", items[0].action);
    };
    assert_eq!(command, "example.task-board.addFile");
    assert_eq!(
        serde_json::from_str::<Value>(args).unwrap()["path"],
        json!(note)
    );
    let mut folder = Vec::new();
    h.app.append_plugin_menu(
        &mut folder,
        "explorer/context",
        Some(json!({ "path": h.root.join("资料"), "directory": true })),
    );
    assert!(folder.is_empty());

    // 3. 打开视图：表单、选择、开关、标签页都由宿主绘制。
    h.app
        .run_plugin_command("example.task-board.open", Vec::new(), "palette");
    let view_id = id.clone();
    h.wait("task view painted", |app| {
        app.plugins.views.iter().any(|v| {
            v.plugin == view_id && v.view == "tasks" && v.fields.iter().any(|f| f.name == "title")
        })
    });
    h.frame("controls-empty");

    // 4. 点击输入框获得焦点，键入文字（真实字符路径），值写入视图状态。
    let title = h
        .view_hit(
            &id,
            "tasks",
            |hit| matches!(&hit.kind, HitKind::Field { name, .. } if name == "title"),
        )
        .unwrap();
    h.click_rect(title);
    assert_eq!(h.app.focus, Focus::PluginField);
    for ch in "写周报".chars() {
        h.app.on_char(ch);
    }
    assert_eq!(h.host().view_state(&id, "tasks")["title"], "写周报");
    h.frame("controls-typing");

    // 5. 下拉选择：弹出选项菜单，选择“高”。
    let select = h
        .view_hit(&id, "tasks", |hit| {
            matches!(hit.kind, HitKind::Select { .. })
        })
        .unwrap();
    h.click_rect(select);
    assert!(
        h.app.overlays.menu.is_some(),
        "select opens its option menu"
    );
    assert_ne!(
        h.app.focus,
        Focus::PluginField,
        "clicking another control blurs the input"
    );
    h.frame("controls-select-menu");
    h.app.overlays.menu = None;
    h.app.run_menu_action(MenuAction::PluginSelect(0));
    assert_eq!(h.host().view_state(&id, "tasks")["priority"], "high");

    // 6. 回到输入框按回车：提交所在表单，插件收到全部控件值并清空标题。
    h.click_rect(title);
    h.app
        .on_key_down(HWND::default(), 0x0d, false, false, false);
    let storage_id = id.clone();
    let root = h.root.clone();
    h.wait("form submission stored", move |_| {
        mochi_plugin_host::storage::Storage::new(&root, &storage_id)
            .get("tasks")
            .unwrap()
            .as_array()
            .is_some_and(|t| t.len() == 1)
    });
    let tasks = h.tasks(&id);
    assert_eq!(tasks[0]["title"], "写周报");
    assert_eq!(tasks[0]["priority"], "high");
    let host = h.host();
    let state_id = id.clone();
    h.wait("title cleared after submit", |_| {
        host.view_state(&state_id, "tasks")["title"] == ""
    });
    // 插件 setState 清空标题：即使输入框仍有焦点，显示的文字也跟随状态。
    h.frame("controls-cleared");
    assert_eq!(h.app.focus, Focus::PluginField);
    assert_eq!(
        h.app.plugin_field_mut().map(|f| f.text().to_owned()),
        Some(String::new())
    );
    let view_id = id.clone();
    h.wait("table row painted", |app| {
        app.plugins
            .views
            .iter()
            .any(|v| v.plugin == view_id && v.hits.iter().any(|hit| hit.action == "toggle"))
    });
    h.frame("controls-added");

    // 7. 点击表格行：插件把任务标记为完成，上下文键 doneCount 变化，
    //    view/title 的“清除已完成任务”按钮出现，命令面板也出现它。
    let row = h
        .view_hit(&id, "tasks", |hit| hit.action == "toggle")
        .unwrap();
    h.click_rect(row);
    let host = h.host();
    h.wait("doneCount context key", |_| {
        host.when("example.task-board.doneCount > 0", &[])
    });
    let view_id = id.clone();
    h.wait("clear button in the view title", |app| {
        app.plugins.views.iter().any(|v| {
            v.plugin == view_id
                && v.title_hits
                    .iter()
                    .any(|(_, c)| c == "example.task-board.clearDone")
        })
    });
    assert!(h
        .app
        .plugin_palette_commands()
        .iter()
        .any(|c| c.id == "example.task-board.clearDone"));
    h.frame("controls-done");

    // 8. 标签页：切换到“按文件”后显示树（界面直接切换，不等插件）。
    let tab = h
        .view_hit(
            &id,
            "tasks",
            |hit| matches!(&hit.kind, HitKind::SetState { name } if name == "tab"),
        )
        .unwrap();
    h.click_rect(tab);
    assert_eq!(h.host().view_state(&id, "tasks")["tab"], "files");
    h.frame("controls-tree");
    assert!(h
        .view_hit(&id, "tasks", |hit| {
            matches!(&hit.kind, HitKind::SetState { name } if name == "expanded")
        })
        .is_some());

    // 9. 标题栏按钮 → 插件确认框 → 取消：任务保留；再次 → 确认：已完成任务被清除。
    let clear = h
        .painted(&id, "tasks")
        .and_then(|v| {
            v.title_hits
                .iter()
                .find(|(_, c)| c == "example.task-board.clearDone")
                .map(|(r, _)| *r)
        })
        .unwrap();
    h.click_rect(clear);
    h.wait("confirm dialog shown", |app| app.overlays.dialog.is_some());
    h.frame("controls-confirm");
    let dismiss = h.app.overlays.dialog.as_ref().unwrap().dismiss.clone();
    assert!(matches!(
        dismiss,
        DialogAction::PluginPrompt { accept: false, .. }
    ));
    h.app.run_dialog_action(dismiss);
    assert!(h.app.overlays.dialog.is_none());
    h.click_rect(clear);
    h.wait("confirm dialog shown again", |app| {
        app.overlays.dialog.is_some()
    });
    assert_eq!(
        h.tasks(&id).as_array().unwrap().len(),
        1,
        "cancel keeps tasks"
    );
    let confirm = h
        .app
        .overlays
        .dialog
        .as_ref()
        .unwrap()
        .buttons
        .last()
        .unwrap();
    assert_eq!(confirm.label, "清除");
    assert_eq!(confirm.kind, ButtonKind::Danger);
    let action = confirm.action.clone();
    h.app.run_dialog_action(action);
    let storage_id = id.clone();
    let root = h.root.clone();
    h.wait("done tasks cleared", move |_| {
        mochi_plugin_host::storage::Storage::new(&root, &storage_id)
            .get("tasks")
            .unwrap()
            .as_array()
            .is_some_and(|t| t.is_empty())
    });

    // 10. 快捷键（when: workspaceOpen）→ 输入框 → 快速选择：两步对话框依次显示。
    assert!(h.app.plugin_keybinding(b'K' as u16, true, false, true));
    h.wait("input box shown", |app| {
        app.overlays
            .dialog
            .as_ref()
            .is_some_and(|d| d.field.is_some())
    });
    h.frame("controls-input-box");
    h.app
        .overlays
        .dialog
        .as_mut()
        .unwrap()
        .field
        .as_mut()
        .unwrap()
        .set_text("快速任务");
    let ok = h
        .app
        .overlays
        .dialog
        .as_ref()
        .unwrap()
        .buttons
        .last()
        .unwrap()
        .action
        .clone();
    h.app.run_dialog_action(ok);
    h.wait("quick pick shown", |app| app.overlays.menu.is_some());
    h.frame("controls-quick-pick");
    let pick = h
        .app
        .overlays
        .menu
        .as_ref()
        .unwrap()
        .items
        .iter()
        .find(|item| item.label == "低")
        .map(|item| item.action.clone())
        .unwrap();
    h.app.overlays.menu = None;
    h.app.run_menu_action(pick);
    let storage_id = id.clone();
    let root = h.root.clone();
    h.wait("quick task stored", move |_| {
        mochi_plugin_host::storage::Storage::new(&root, &storage_id)
            .get("tasks")
            .unwrap()
            .as_array()
            .is_some_and(|t| t.len() == 1)
    });
    assert_eq!(h.tasks(&id)[0]["priority"], "low");

    // 11. 关闭对话框（例如点空白）等同取消：插件得到 undefined，不添加任务。
    assert!(h.app.plugin_keybinding(b'K' as u16, true, false, true));
    h.wait("input box shown again", |app| app.overlays.dialog.is_some());
    h.app.close_dialog();
    for _ in 0..10 {
        h.frame("controls-after-dismiss");
    }
    assert!(h.app.overlays.dialog.is_none() && h.app.overlays.menu.is_none());
    assert_eq!(h.tasks(&id).as_array().unwrap().len(), 1);
}

#[test]
fn untrusted_plugin_row_disables_switch_until_trusted() {
    use super::plugin_settings::Action;
    use crate::ui::draw::DrawCmd;

    let mut h = Harness::new("untrusted-switch");
    let id = h.install_example("word-count");
    h.app.ensure_plugin_host();
    h.wait_state(&id, "untrusted word count", |s| {
        *s == PluginState::Untrusted
    });

    h.app.open_settings("plugins");
    h.app.paint(HWND::default()).unwrap();

    // 待信任插件显示“信任”按钮，不注册右侧开关点击区，并以半透明禁用态绘制关闭开关。
    assert!(h
        .app
        .plugins
        .manage
        .settings
        .button_rect(&Action::Trust(id.clone()))
        .is_some());
    assert!(h
        .app
        .plugins
        .manage
        .settings
        .button_rect(&Action::Toggle(id.clone()))
        .is_none());
    assert!(h.app.list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::BeginOpacity { opacity, .. } if (*opacity - 0.42).abs() < 1e-5
    )));

    // 点击开关所在几何位置或直接触发 toggle 均不会改变插件的启用状态。
    let more = h
        .app
        .plugins
        .manage
        .settings
        .button_rect(&Action::Manage(id.clone()))
        .expect("manage button");
    let switch_center_x = more.left - 34.0;
    let switch_center_y = (more.top + more.bottom) * 0.5;
    h.app
        .on_settings_content_click(switch_center_x, switch_center_y);
    h.app.run_plugin_settings_action(&id, "toggle");
    let service = mochi_core::plugins::PluginService::new(&h.root);
    assert!(
        service
            .list()
            .unwrap()
            .iter()
            .find(|p| p.manifest.id == id)
            .unwrap()
            .enabled,
        "clicking disabled switch must not toggle plugin.enabled"
    );

    // 即便磁盘上 enabled 曾为 false，只要尚未信任，设置行仍展示待信任且禁用开关。
    service.set_enabled(&id, false).unwrap();
    h.app.reload_plugins();
    h.wait_state(&id, "disabled untrusted plugin", |s| {
        *s == PluginState::Disabled
    });
    h.app.paint(HWND::default()).unwrap();
    assert!(h
        .app
        .plugins
        .manage
        .settings
        .button_rect(&Action::Trust(id.clone()))
        .is_some());
    assert!(h
        .app
        .plugins
        .manage
        .settings
        .button_rect(&Action::Toggle(id.clone()))
        .is_none());

    // 点击“信任”后自动启用并激活，右侧开关立即恢复可交互。
    h.click_row_button(&id, TRUST);
    h.wait_state(&id, "trusted word count active", |s| {
        *s == PluginState::Active
    });
    h.app.paint(HWND::default()).unwrap();
    assert!(h
        .app
        .plugins
        .manage
        .settings
        .button_rect(&Action::Toggle(id.clone()))
        .is_some());
    h.click_row_button(&id, ENABLE);
    h.wait_state(&id, "disabled after trust", |s| *s == PluginState::Disabled);
}

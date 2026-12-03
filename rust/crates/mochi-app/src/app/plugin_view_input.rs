//! 插件视图控件的交互、插件对话框（输入框 / 快速选择 / 确认）、插件菜单与上下文键。
//!
//! 控件值保存在宿主的视图状态里：界面直接写入（`PluginHost::set_view_state`）并重绘，
//! 带 `id` 的控件额外通知插件。插件对话框排队显示，一次只显示一个；用户关闭对话框时
//! 插件得到 `undefined`（确认框得到 `false`）。
use super::*;
use crate::ui::plugin_view::{HitKind, PaintedField};
use mochi_plugin_host::PluginHost;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// 等待显示的插件对话框。
pub(super) struct PendingPrompt {
    pub(super) plugin: String,
    pub(super) ticket: u64,
    pub(super) kind: String,
    pub(super) options: Value,
}

/// 正在显示的插件对话框。
pub(super) struct ActivePrompt {
    plugin: String,
    ticket: u64,
    kind: String,
}

/// 下拉选择打开的选项菜单。
pub(super) struct PendingSelect {
    plugin: String,
    view: String,
    name: String,
    action: String,
    values: Vec<Value>,
}

/// 插件视图里获得焦点的输入框：`(插件, 视图, 控件名)`。
pub(super) type FieldFocus = (String, String, String);

impl App {
    // ---------- 控件 ----------

    /// 视图点击命中后的处理。
    pub(super) fn plugin_view_hit(
        &mut self,
        host: &PluginHost,
        plugin: &str,
        view: &str,
        hit: crate::ui::plugin_view::Hit,
        x: f32,
        y: f32,
    ) {
        let field_hit = matches!(hit.kind, HitKind::Field { .. });
        if !field_hit {
            self.plugin_blur_field();
        }
        match hit.kind {
            HitKind::Action => host.view_action(plugin, view, &hit.action, hit.value),
            HitKind::Field { name, multiline } => {
                self.plugins.field_focus = Some((plugin.to_owned(), view.to_owned(), name.clone()));
                if let Some(field) = self
                    .plugins
                    .view_fields
                    .get_mut(&(plugin.to_owned(), view.to_owned()))
                    .and_then(|fields| fields.get_mut(&name))
                    .map(|slot| &mut slot.field)
                {
                    if multiline {
                        field.multiline_click(hit.rect, x, y);
                    } else {
                        field.click(x, false);
                    }
                }
                self.focus = Focus::PluginField;
                self.sync_input_scopes();
            }
            HitKind::SetState { name } => {
                host.set_view_state(plugin, view, &name, hit.value.clone());
                if !hit.action.is_empty() {
                    host.view_action(plugin, view, &hit.action, hit.value);
                }
            }
            HitKind::Select { name, options } => {
                let items = options
                    .iter()
                    .enumerate()
                    .map(|(index, (value, label))| {
                        MenuItem::new(label.clone(), MenuAction::PluginSelect(index))
                            .checked(*value == hit.value)
                    })
                    .collect();
                self.plugins.select = Some(PendingSelect {
                    plugin: plugin.to_owned(),
                    view: view.to_owned(),
                    name,
                    action: hit.action,
                    values: options.into_iter().map(|(value, _)| value).collect(),
                });
                self.overlays.menu = Some(Menu::open_at(
                    items,
                    hit.rect.left,
                    hit.rect.bottom + 4.0,
                    self.renderer.viewport(),
                ));
            }
            HitKind::Submit { names } => {
                self.plugin_submit_form(host, plugin, view, &hit.action, &names)
            }
        }
        self.invalidate_main();
    }

    pub(super) fn plugin_select_option(&mut self, index: usize) {
        let Some(select) = self.plugins.select.take() else {
            return;
        };
        let (Some(host), Some(value)) =
            (self.plugins.host.clone(), select.values.get(index).cloned())
        else {
            return;
        };
        host.set_view_state(&select.plugin, &select.view, &select.name, value.clone());
        if !select.action.is_empty() {
            host.view_action(&select.plugin, &select.view, &select.action, value);
        }
        self.invalidate_main();
    }

    /// 表单提交：动作值是表单内全部具名控件的当前值。
    fn plugin_submit_form(
        &mut self,
        host: &PluginHost,
        plugin: &str,
        view: &str,
        action: &str,
        names: &[String],
    ) {
        let state = host.view_state(plugin, view);
        let values: serde_json::Map<String, Value> = names
            .iter()
            .map(|name| {
                (
                    name.clone(),
                    state.get(name).cloned().unwrap_or(Value::Null),
                )
            })
            .collect();
        host.view_action(plugin, view, action, Value::Object(values));
    }

    pub(super) fn plugin_blur_field(&mut self) {
        self.plugins.field_focus = None;
        if self.focus == Focus::PluginField {
            self.focus = Focus::Main;
            self.sync_input_scopes();
        }
    }

    /// 当前视图里获得焦点的输入框名称（只有 `Focus::PluginField` 时才有）。
    pub(super) fn plugin_focused_field(&self, plugin: &str, view: &str) -> Option<String> {
        if self.focus != Focus::PluginField {
            return None;
        }
        self.plugins
            .field_focus
            .as_ref()
            .filter(|(p, v, _)| p == plugin && v == view)
            .map(|(_, _, name)| name.clone())
    }

    /// 焦点输入框在上一帧的绘制信息。
    fn plugin_painted_field(&self) -> Option<(FieldFocus, PaintedField, Vec<PaintedField>)> {
        let focus = self.plugins.field_focus.clone()?;
        let painted = self
            .plugins
            .views
            .iter()
            .find(|v| v.plugin == focus.0 && v.view == focus.1)?;
        let field = painted.fields.iter().find(|f| f.name == focus.2)?.clone();
        Some((focus, field, painted.fields.clone()))
    }

    pub(super) fn plugin_field_mut(&mut self) -> Option<&mut TextField> {
        let (plugin, view, name) = self.plugins.field_focus.as_ref()?;
        self.plugins
            .view_fields
            .get_mut(&(plugin.clone(), view.clone()))?
            .get_mut(name)
            .map(|slot| &mut slot.field)
    }

    /// 把焦点输入框的文字写回视图状态。
    fn plugin_store_field(&mut self) -> Option<String> {
        let (plugin, view, name) = self.plugins.field_focus.clone()?;
        let slot = self
            .plugins
            .view_fields
            .get_mut(&(plugin.clone(), view.clone()))?
            .get_mut(&name)?;
        let text = slot.field.text().to_owned();
        // 用户自己的输入：记为已同步，绘制时不会被当成插件的修改。
        slot.synced = text.clone();
        if let Some(host) = &self.plugins.host {
            host.set_view_state(&plugin, &view, &name, Value::String(text.clone()));
        }
        Some(text)
    }

    pub(super) fn plugin_field_char(&mut self, ch: char) -> bool {
        let changed = self.plugin_field_mut().is_some_and(|f| f.char(ch));
        if changed {
            self.plugin_store_field();
            self.invalidate_main();
        }
        changed
    }

    pub(super) fn plugin_field_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        let Some((focus, painted, fields)) = self.plugin_painted_field() else {
            // 视图已经不可见：放弃焦点，按键交给其他处理。
            self.plugin_blur_field();
            return false;
        };
        if key == 9 {
            if let Some(index) = fields.iter().position(|f| f.name == focus.2) {
                let next = if shift {
                    (index + fields.len() - 1) % fields.len()
                } else {
                    (index + 1) % fields.len()
                };
                self.plugins.field_focus = Some((focus.0, focus.1, fields[next].name.clone()));
                self.invalidate_main();
            }
            return true;
        }
        let Some(field) = self.plugin_field_mut() else {
            return false;
        };
        let result = if painted.multiline {
            field.multiline_key(painted.rect, key, shift, ctrl)
        } else {
            field.key(key, shift, ctrl)
        };
        match result {
            FieldKey::Edited => {
                self.plugin_store_field();
            }
            FieldKey::Submit => {
                let text = self.plugin_store_field().unwrap_or_default();
                if let Some(host) = self.plugins.host.clone() {
                    if !painted.submit_action.is_empty() {
                        host.view_action(&focus.0, &focus.1, &painted.submit_action, json!(text));
                    } else if let Some((form, names)) = &painted.form {
                        if !form.is_empty() {
                            self.plugin_submit_form(&host, &focus.0, &focus.1, form, names);
                        }
                    }
                }
            }
            FieldKey::Cancel => self.plugin_blur_field(),
            FieldKey::Ignored => return false,
        }
        self.invalidate_main();
        true
    }

    // ---------- 对话框 ----------

    /// 每帧调用：显示排队的插件对话框；对话框被其他途径关闭时按取消回答插件。
    pub(super) fn plugin_pump_prompts(&mut self) {
        if let Some(active) = &self.plugins.active_prompt {
            let gone = match active.kind.as_str() {
                "pick" => self.overlays.menu.is_none(),
                _ => self.overlays.dialog.is_none(),
            };
            if gone {
                let ticket = active.ticket;
                self.plugin_resolve_prompt(ticket, Value::Null);
            } else {
                return;
            }
        }
        if self.overlays.dialog.is_some() || self.overlays.menu.is_some() {
            return;
        }
        let Some(prompt) = self.plugins.prompts.pop_front() else {
            return;
        };
        let name = self.plugin_display_name_for_prompt(&prompt.plugin);
        let text = |key: &str| {
            prompt
                .options
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned()
        };
        let or = |value: String, fallback: &str| {
            if value.is_empty() {
                fallback.to_owned()
            } else {
                value
            }
        };
        let ticket = prompt.ticket;
        match prompt.kind.as_str() {
            "pick" => {
                let items: Vec<MenuItem<MenuAction>> = prompt
                    .options
                    .get("items")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .map(|(index, item)| {
                        let label = item.get("label").and_then(Value::as_str).unwrap_or("");
                        let description = item
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let shown = if description.is_empty() {
                            label.to_owned()
                        } else {
                            format!("{label} — {description}")
                        };
                        MenuItem::new(shown, MenuAction::PluginPick(ticket, index))
                            .search_terms(description.to_owned())
                    })
                    .collect();
                let viewport = self.renderer.viewport();
                let placeholder = or(text("placeholder"), &name);
                // 像命令面板一样水平居中：先按内容测出菜单宽度。
                let width = Menu::open_searchable(items.clone(), 0.0, 0.0, viewport, &placeholder)
                    .rect
                    .width();
                let x = viewport.left + (viewport.width() - width).max(0.0) / 2.0;
                self.overlays.menu = Some(Menu::open_searchable(
                    items,
                    x,
                    viewport.top + 96.0,
                    viewport,
                    &placeholder,
                ));
            }
            "input" => {
                let mut field = TextField::new(text("placeholder")).with_text(&text("value"));
                field.select_all();
                self.overlays.dialog = Some(Dialog {
                    title: or(text("title"), &name),
                    description: text("prompt"),
                    field: Some(field),
                    fields: Vec::new(),
                    active_field: 0,
                    error: String::new(),
                    note: None,
                    buttons: vec![
                        DialogButton {
                            label: mochi_i18n::text("app.common.cancel").into(),
                            kind: ButtonKind::Ghost,
                            action: DialogAction::PluginPrompt {
                                ticket,
                                accept: false,
                            },
                        },
                        DialogButton {
                            label: mochi_i18n::text("app.common.confirm").into(),
                            kind: ButtonKind::Primary,
                            action: DialogAction::PluginPrompt {
                                ticket,
                                accept: true,
                            },
                        },
                    ],
                    dismiss: DialogAction::PluginPrompt {
                        ticket,
                        accept: false,
                    },
                    hover: None,
                });
                self.focus = Focus::Dialog;
            }
            _ => {
                let danger = prompt.options.get("danger").and_then(Value::as_bool) == Some(true);
                self.overlays.dialog = Some(Dialog {
                    title: or(text("title"), &name),
                    description: text("message"),
                    field: None,
                    fields: Vec::new(),
                    active_field: 0,
                    error: String::new(),
                    note: None,
                    buttons: vec![
                        DialogButton {
                            label: or(text("cancelLabel"), mochi_i18n::text("app.common.cancel")),
                            kind: ButtonKind::Ghost,
                            action: DialogAction::PluginPrompt {
                                ticket,
                                accept: false,
                            },
                        },
                        DialogButton {
                            label: or(text("confirmLabel"), mochi_i18n::text("app.common.confirm")),
                            kind: if danger {
                                ButtonKind::Danger
                            } else {
                                ButtonKind::Primary
                            },
                            action: DialogAction::PluginPrompt {
                                ticket,
                                accept: true,
                            },
                        },
                    ],
                    dismiss: DialogAction::PluginPrompt {
                        ticket,
                        accept: false,
                    },
                    hover: None,
                });
                self.focus = Focus::Dialog;
            }
        }
        self.plugins.active_prompt = Some(ActivePrompt {
            plugin: prompt.plugin,
            ticket,
            kind: prompt.kind,
        });
        self.sync_input_scopes();
        self.invalidate_main();
    }

    fn plugin_display_name_for_prompt(&self, id: &str) -> String {
        self.plugin_host()
            .and_then(|host| host.with_registry(|r| r.plugins.get(id).map(|p| p.name.clone())))
            .unwrap_or_else(|| id.to_owned())
    }

    /// 按钮回答插件的输入框 / 确认框。
    pub(super) fn plugin_answer_dialog(&mut self, ticket: u64, accept: bool) {
        let kind = self
            .plugins
            .active_prompt
            .as_ref()
            .filter(|a| a.ticket == ticket)
            .map(|a| a.kind.clone());
        let value = match (kind.as_deref(), accept) {
            (Some("input"), true) => Value::String(
                self.overlays
                    .dialog
                    .as_ref()
                    .and_then(|d| d.field.as_ref())
                    .map(|f| f.text().to_owned())
                    .unwrap_or_default(),
            ),
            (Some("confirm"), accept) => Value::Bool(accept),
            _ => Value::Null,
        };
        self.close_dialog();
        self.plugin_resolve_prompt(ticket, value);
    }

    pub(super) fn plugin_resolve_prompt(&mut self, ticket: u64, value: Value) {
        let Some(active) = self.plugins.active_prompt.take() else {
            return;
        };
        if active.ticket != ticket {
            self.plugins.active_prompt = Some(active);
            return;
        }
        if let Some(host) = &self.plugins.host {
            host.resolve_prompt(&active.plugin, ticket, value);
        }
        self.invalidate_main();
    }

    // ---------- 菜单 ----------

    /// 把插件在 `location` 贡献的菜单项追加到 `items`。`args` 作为命令的唯一参数。
    pub(super) fn append_plugin_menu(
        &self,
        items: &mut Vec<MenuItem<MenuAction>>,
        location: &str,
        args: Option<Value>,
    ) {
        let Some(host) = self.plugin_host() else {
            return;
        };
        // 编辑器右键菜单的命令参数是当前文档路径。
        let args = args.or_else(|| {
            (location == "editor/context").then(|| {
                json!({ "path": self.shell.active().and_then(|t| t.path()).map(Path::to_path_buf) })
            })
        });
        // 菜单目标作为额外的上下文键：menuPath / menuExtname / menuDirectory。
        let mut extra: Vec<(&str, Value)> = Vec::new();
        if let Some(path) = args
            .as_ref()
            .and_then(|a| a.get("path"))
            .and_then(Value::as_str)
        {
            extra.push(("menuPath", json!(path)));
            let extname = Path::new(path)
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                .unwrap_or_default();
            extra.push(("menuExtname", json!(extname)));
        }
        if let Some(directory) = args.as_ref().and_then(|a| a.get("directory")) {
            extra.push(("menuDirectory", directory.clone()));
        }
        let entries = host.with_registry(|r| {
            r.visible_menu(location, &extra)
                .into_iter()
                .filter_map(|entry| {
                    let command = r.command_owner(&entry.command)?;
                    Some((
                        entry.command.clone(),
                        command.title.clone(),
                        r.command_enabled(&entry.command),
                    ))
                })
                .collect::<Vec<_>>()
        });
        let encoded = args.map(|a| a.to_string()).unwrap_or_default();
        for (index, (command, title, enabled)) in entries.into_iter().enumerate() {
            let item = MenuItem::new(title, MenuAction::PluginCommand(command, encoded.clone()))
                .icon(Icon::PUZZLE)
                .disabled(!enabled);
            items.push(if index == 0 { item.separated() } else { item });
        }
    }

    pub(super) fn run_plugin_menu_command(&mut self, command: &str, args: &str) {
        let args = serde_json::from_str::<Value>(args)
            .map(|value| vec![value])
            .unwrap_or_default();
        self.run_plugin_command(command, args, "menu");
    }

    /// 视图标题栏的插件命令（`view/title`）：`(标题, 命令, 是否可用)`。
    pub(super) fn plugin_view_title_actions(
        &self,
        plugin: &str,
        view: &str,
    ) -> Vec<(String, String, bool)> {
        let Some(host) = self.plugin_host() else {
            return Vec::new();
        };
        host.with_registry(|r| {
            r.visible_menu("view/title", &[("view", json!(view))])
                .into_iter()
                .filter(|entry| entry.plugin == plugin)
                .filter_map(|entry| {
                    let command = r.command_owner(&entry.command)?;
                    Some((
                        command.title.clone(),
                        entry.command.clone(),
                        r.command_enabled(&entry.command),
                    ))
                })
                .take(4)
                .collect()
        })
    }

    // ---------- 上下文键 ----------

    /// 应用提供给 `when` 表达式的上下文键（`catalog::CONTEXT_KEYS`）。
    pub(super) fn plugin_app_context(&self) -> BTreeMap<String, Value> {
        fn camel(debug: String) -> String {
            let mut chars = debug.chars();
            match chars.next() {
                Some(first) => first.to_lowercase().chain(chars).collect(),
                None => String::new(),
            }
        }
        let tab = self.shell.active();
        let path = tab.and_then(|t| t.path()).map(Path::to_path_buf);
        let filename = path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let extname = path
            .as_ref()
            .and_then(|p| p.extension())
            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        let editor_open = tab.and_then(|t| t.buffer()).is_some();
        let right_panel = if self.state.ai_panel_open {
            camel(format!("{:?}", self.state.right_panel))
        } else {
            String::new()
        };
        let mut context = BTreeMap::new();
        let mut set = |key: &str, value: Value| {
            context.insert(key.to_owned(), value);
        };
        set("workspaceOpen", json!(self.shell.workspace().is_some()));
        set("mainView", json!(camel(format!("{:?}", self.state.view))));
        set("editorOpen", json!(editor_open));
        set("editorFocus", json!(self.editing_file()));
        set("editorDirty", json!(tab.is_some_and(|t| t.dirty())));
        set(
            "editorHasSelection",
            json!(tab
                .and_then(|t| t.buffer())
                .is_some_and(|b| b.has_selection())),
        );
        set(
            "resourcePath",
            json!(path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default()),
        );
        set("resourceFilename", json!(filename));
        set("resourceExtname", json!(extname));
        set("rightPanel", json!(right_panel));
        set("aiRunning", json!(self.ai.run.is_some()));
        set("isDark", json!(self.state.dark));
        set("platform", json!("windows"));
        set("locale", json!(mochi_i18n::locale()));
        context
    }
}

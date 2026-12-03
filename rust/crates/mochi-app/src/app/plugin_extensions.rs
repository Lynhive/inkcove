//! 扩展平台 2.0 的应用侧接入：插件外观（主题、图标包、语法高亮、布局预设）、
//! 格式化器、导航与窗口事件、工作流插件节点和运行完成事件。
use super::*;
use mochi_core::foundation::work_pool;
use mochi_plugin_host::{PluginHost, PluginInfo, PluginState};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// 选中的插件主题 / 图标包：`<插件 id>/<贡献 id>`，空为默认。
pub(super) const THEME_SETTING: &str = "appearance.pluginTheme";
pub(super) const ICON_PACK_SETTING: &str = "appearance.pluginIconPack";
const THEME_COMMAND: &str = "mochi.pluginTheme:";
const ICON_COMMAND: &str = "mochi.pluginIconPack:";
const LAYOUT_COMMAND: &str = "mochi.pluginLayout:";
pub(super) const FORMAT_COMMAND: &str = "mochi.formatDocument";
const FORMAT_WAIT: Duration = Duration::from_secs(10);
const WORKFLOW_POLL: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct ExtensionState {
    appearance_key: Option<(u64, u64)>,
    icon_key: String,
    navigation: Option<(String, Option<String>)>,
    focused: Option<bool>,
    workflow_seen: Option<i64>,
    workflow_polled: Option<Instant>,
    formats: Vec<Receiver<Formatted>>,
    /// 插件文件预览：路径 → 渲染结果（`None` 为加载中）。
    previews: HashMap<PathBuf, Preview>,
}

enum Preview {
    Loading(Receiver<std::result::Result<Value, String>>),
    Ready(std::result::Result<Value, String>),
}

struct Formatted {
    path: PathBuf,
    revision: u64,
    result: std::result::Result<String, String>,
}

/// 外观类贡献只是数据：声明式插件与尚未激活的代码插件都可以提供；停用、未信任或失败的不行。
fn appearance_plugins(host: &PluginHost) -> Vec<PluginInfo> {
    host.plugins()
        .into_iter()
        .filter(|p| {
            matches!(
                p.state,
                PluginState::Declarative
                    | PluginState::Inactive
                    | PluginState::Activating
                    | PluginState::Active
            )
        })
        .collect()
}

fn split_ref(value: &str) -> Option<(&str, &str)> {
    value
        .split_once('/')
        .filter(|(p, i)| !p.is_empty() && !i.is_empty())
}

/// 插件包内的相对文件（拒绝绝对路径与 `..`）。
fn package_file(directory: &Path, relative: &str) -> Option<String> {
    let rel = Path::new(relative);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    let path = directory.join(rel);
    (std::fs::metadata(&path).ok()?.len() <= 64 * 1024)
        .then(|| std::fs::read_to_string(path).ok())
        .flatten()
}

impl App {
    /// 每帧调用（插件宿主存在时）：同步外观贡献、广播导航与窗口焦点、轮询工作流与格式化结果。
    pub(super) fn plugin_extensions_observe(&mut self, host: &PluginHost) {
        self.plugin_sync_appearance(host);
        let context = self.plugin_app_context();
        let navigation = (
            context
                .get("mainView")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            context
                .get("resourcePath")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
                .map(str::to_owned),
        );
        if self.plugins.ext.navigation.as_ref() != Some(&navigation) {
            if self.plugins.ext.navigation.is_some() {
                host.emit(
                    "navigation.changed",
                    json!({ "mainView": navigation.0, "path": navigation.1 }),
                );
            }
            self.plugins.ext.navigation = Some(navigation);
        }
        self.plugin_poll_workflow_runs(host);
        self.plugin_take_formatted();
    }

    pub(super) fn plugin_window_focus(&mut self, focused: bool) {
        if self.plugins.ext.focused == Some(focused) {
            return;
        }
        self.plugins.ext.focused = Some(focused);
        if let Some(host) = self.plugin_host() {
            host.emit("window.focusChanged", json!({ "focused": focused }));
        }
    }

    fn plugin_sync_appearance(&mut self, host: &PluginHost) {
        let key = (host.revision(), self.settings.revision());
        if self.plugins.ext.appearance_key == Some(key) {
            return;
        }
        if self
            .plugins
            .ext
            .appearance_key
            .is_some_and(|(revision, _)| revision != key.0)
        {
            self.plugins.ext.previews.clear();
        }
        self.plugins.ext.appearance_key = Some(key);
        let plugins = appearance_plugins(host);
        let selected_theme = self.settings.get(THEME_SETTING).unwrap_or_default();
        let theme = split_ref(&selected_theme).and_then(|(plugin, id)| {
            let info = plugins.iter().find(|p| p.id == plugin)?;
            let theme = info
                .manifest
                .contributes()
                .themes
                .iter()
                .find(|t| t.id == id)?
                .clone();
            Some(crate::ui::theme::PluginTheme {
                dark: theme.dark,
                colors: theme
                    .colors
                    .iter()
                    .filter_map(|(token, value)| {
                        Some((token.clone(), mochi_core::plugins::parse_color(value)?))
                    })
                    .collect(),
            })
        });
        let mut changed = crate::ui::theme::set_plugin_theme(theme);

        let selected_pack = self.settings.get(ICON_PACK_SETTING).unwrap_or_default();
        let icon_key = split_ref(&selected_pack)
            .and_then(|(plugin, _)| plugins.iter().find(|p| p.id == plugin))
            .map(|p| format!("{selected_pack}@{}", p.fingerprint))
            .unwrap_or_default();
        if icon_key != self.plugins.ext.icon_key {
            self.plugins.ext.icon_key = icon_key;
            let icons: Vec<(String, String)> = split_ref(&selected_pack)
                .and_then(|(plugin, id)| {
                    let info = plugins.iter().find(|p| p.id == plugin)?;
                    let pack = info
                        .manifest
                        .contributes()
                        .icon_packs
                        .iter()
                        .find(|p| p.id == id)?
                        .clone();
                    Some(
                        pack.icons
                            .iter()
                            .filter_map(|(name, file)| {
                                Some((name.clone(), package_file(&info.directory, file)?))
                            })
                            .collect(),
                    )
                })
                .unwrap_or_default();
            crate::ui::icons::set_overrides(&icons);
            changed = true;
        }

        let mut syntaxes = Vec::new();
        for info in &plugins {
            for syntax in &info.manifest.contributes().syntaxes {
                let rules: Vec<_> = syntax
                    .rules
                    .iter()
                    .filter_map(|rule| {
                        let token = crate::ui::highlight::plugin_token(&rule.token)?;
                        let regex = regex::RegexBuilder::new(&rule.pattern)
                            .size_limit(256 * 1024)
                            .build()
                            .ok()?;
                        Some((token, regex))
                    })
                    .collect();
                let mut names = vec![syntax.language.to_ascii_lowercase()];
                names.extend(syntax.aliases.iter().map(|a| a.to_ascii_lowercase()));
                syntaxes.push(crate::ui::highlight::PluginSyntax { names, rules });
            }
        }
        crate::ui::highlight::set_plugin_syntaxes(syntaxes);
        if changed {
            self.invalidate_main();
            self.invalidate_workspace_panes();
        }
    }

    /// 命令面板中的外观与格式化命令。
    pub(super) fn plugin_extension_commands(&self) -> Vec<crate::ui::command::ExtraCommand> {
        let Some(host) = self.plugin_host() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let category = mochi_i18n::text("app.plugins.extensions.category").to_owned();
        let command =
            |id: String, title: String, description: String| crate::ui::command::ExtraCommand {
                id,
                title,
                category: category.clone(),
                description,
            };
        let current_theme = self.settings.get(THEME_SETTING).unwrap_or_default();
        let current_pack = self.settings.get(ICON_PACK_SETTING).unwrap_or_default();
        for info in appearance_plugins(host) {
            let c = info.manifest.contributes();
            for theme in &c.themes {
                out.push(command(
                    format!("{THEME_COMMAND}{}/{}", info.id, theme.id),
                    if mochi_i18n::is_english() {
                        format!("Use theme: {}", theme.label)
                    } else {
                        format!("使用主题：{}", theme.label)
                    },
                    format!(
                        "{}（{}，{}）",
                        info.name,
                        if theme.dark {
                            mochi_i18n::pick("深色", "Dark")
                        } else {
                            mochi_i18n::pick("浅色", "Light")
                        },
                        info.id
                    ),
                ));
            }
            for pack in &c.icon_packs {
                out.push(command(
                    format!("{ICON_COMMAND}{}/{}", info.id, pack.id),
                    if mochi_i18n::is_english() {
                        format!("Use icon pack: {}", pack.label)
                    } else {
                        format!("使用图标包：{}", pack.label)
                    },
                    if mochi_i18n::is_english() {
                        format!("{} ({} icons)", info.name, pack.icons.len())
                    } else {
                        format!("{}（{} 个图标）", info.name, pack.icons.len())
                    },
                ));
            }
            for layout in &c.layouts {
                out.push(command(
                    format!("{LAYOUT_COMMAND}{}/{}", info.id, layout.id),
                    if mochi_i18n::is_english() {
                        format!("Apply layout: {}", layout.label)
                    } else {
                        format!("应用布局：{}", layout.label)
                    },
                    layout.description.clone(),
                ));
            }
        }
        if !current_theme.is_empty() {
            out.push(command(
                THEME_COMMAND.into(),
                mochi_i18n::pick("恢复默认主题", "Reset to Default Theme").into(),
                String::new(),
            ));
        }
        if !current_pack.is_empty() {
            out.push(command(
                ICON_COMMAND.into(),
                mochi_i18n::pick("恢复默认图标", "Reset to Default Icons").into(),
                String::new(),
            ));
        }
        if self.active_formatter(host).is_some() {
            out.push(command(
                FORMAT_COMMAND.into(),
                mochi_i18n::pick("格式化文档", "Format Document").into(),
                mochi_i18n::pick(
                    "使用插件提供的格式化器",
                    "Format using a plugin-provided formatter",
                )
                .into(),
            ));
        }
        out
    }

    /// 应用侧处理的扩展命令；返回是否已处理。
    pub(super) fn run_plugin_extension_command(&mut self, id: &str) -> bool {
        if id == FORMAT_COMMAND {
            self.plugin_format_document();
            return true;
        }
        if let Some(value) = id.strip_prefix(THEME_COMMAND) {
            self.settings.set(THEME_SETTING, value);
        } else if let Some(value) = id.strip_prefix(ICON_COMMAND) {
            self.settings.set(ICON_PACK_SETTING, value);
        } else if let Some(value) = id.strip_prefix(LAYOUT_COMMAND) {
            if let Err(error) = self.apply_plugin_layout(value) {
                self.show_global_error_in(crate::ui::notifications::Category::Automation, error);
            }
            return true;
        } else {
            return false;
        }
        let _ = self.settings.flush();
        self.plugins.ext.appearance_key = None;
        self.invalidate_main();
        true
    }

    fn apply_plugin_layout(&mut self, reference: &str) -> std::result::Result<(), String> {
        let host = self.plugin_host().cloned().ok_or(mochi_i18n::pick(
            "插件宿主未启动",
            "Plugin host is not running",
        ))?;
        let (plugin, id) = split_ref(reference)
            .ok_or(mochi_i18n::pick("布局引用无效", "Invalid layout reference"))?;
        let info = appearance_plugins(&host)
            .into_iter()
            .find(|p| p.id == plugin)
            .ok_or_else(|| {
                if mochi_i18n::is_english() {
                    format!("Plugin {plugin} is unavailable")
                } else {
                    format!("插件 {plugin} 不可用")
                }
            })?;
        let layout = info
            .manifest
            .contributes()
            .layouts
            .iter()
            .find(|l| l.id == id)
            .cloned()
            .ok_or_else(|| {
                if mochi_i18n::is_english() {
                    format!("Plugin {plugin} does not provide layout {id}")
                } else {
                    format!("插件 {plugin} 没有布局 {id}")
                }
            })?;
        let app_settings = mochi_core::app_settings::AppSettings::new(Arc::clone(&self.settings));
        for (key, value) in &layout.settings {
            // 清单校验已限制前缀；这里再检查一次，避免旧清单绕过。
            if !mochi_core::plugins::LAYOUT_SETTING_PREFIXES
                .iter()
                .any(|p| key.starts_with(p))
            {
                return Err(if mochi_i18n::is_english() {
                    format!("Layout cannot modify setting {key}")
                } else {
                    format!("布局不能修改设置 {key}")
                });
            }
            match mochi_core::app_settings::descriptor(key) {
                Some(descriptor) => {
                    let coerced = mochi_core::app_settings::coerce(descriptor, value)?;
                    app_settings.write(descriptor, &coerced.value);
                }
                None => self.settings.set(
                    key,
                    &match value {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    },
                ),
            }
        }
        let _ = self.settings.flush();
        self.refresh_shared_settings();
        self.show_global_notice_in(
            crate::ui::notifications::Category::Automation,
            if mochi_i18n::is_english() {
                format!("Applied layout \"{}\" ({})", layout.label, info.name)
            } else {
                format!("已应用布局「{}」（{}）", layout.label, info.name)
            },
        );
        Ok(())
    }

    /// 当前文件可用的格式化器：`(插件, 实现 id)`。
    fn active_formatter(&self, host: &PluginHost) -> Option<(String, String)> {
        let path = self.shell.active()?.path()?.to_path_buf();
        let extension = path
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy().to_ascii_lowercase()))?;
        host.service_providers("formatter")
            .into_iter()
            .find(|s| {
                s.contribution["extensions"].as_array().is_some_and(|list| {
                    list.iter()
                        .filter_map(Value::as_str)
                        .any(|e| e.eq_ignore_ascii_case(&extension))
                })
            })
            .map(|s| (s.plugin, s.id))
    }

    /// 在后台线程调用格式化器；结果回来时内容未变化才替换全文（一步撤销）。
    pub(super) fn plugin_format_document(&mut self) {
        let Some(host) = self.plugin_host().cloned() else {
            return;
        };
        let Some((plugin, formatter)) = self.active_formatter(&host) else {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Automation,
                mochi_i18n::pick(
                    "没有插件为当前文件类型提供格式化器",
                    "No plugin provides a formatter for this file type",
                ),
            );
            return;
        };
        let Some(tab) = self.shell.active() else {
            return;
        };
        let (Some(path), Some(buffer)) = (tab.path().map(Path::to_path_buf), tab.buffer()) else {
            return;
        };
        let content = buffer.text().to_owned();
        let revision = buffer.revision();
        let (tx, rx) = channel();
        self.plugins.ext.formats.push(rx);
        let hwnd_raw = self.hwnd_raw;
        work_pool::interactive()
            .spawn(move || {
                let result = host
                    .call_service(
                        &plugin,
                        "formatter",
                        &formatter,
                        json!({ "path": path, "content": content }),
                        FORMAT_WAIT,
                    )
                    .and_then(|value| {
                        value.as_str().map(str::to_owned).ok_or_else(|| {
                            mochi_i18n::pick(
                                "格式化器应返回字符串",
                                "Formatter must return a string",
                            )
                            .to_owned()
                        })
                    });
                let _ = tx.send(Formatted {
                    path,
                    revision,
                    result,
                });
                if hwnd_raw != 0 {
                    // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            Some(windows::Win32::Foundation::HWND(hwnd_raw as *mut _)),
                            platform::WM_APP_PLUGINS,
                            windows::Win32::Foundation::WPARAM(0),
                            windows::Win32::Foundation::LPARAM(0),
                        );
                    }
                }
            })
            .expect("submit worker task");
    }

    fn plugin_take_formatted(&mut self) {
        let mut done = Vec::new();
        self.plugins.ext.formats.retain(|rx| match rx.try_recv() {
            Ok(result) => {
                done.push(result);
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(_) => false,
        });
        for formatted in done {
            match formatted.result {
                Ok(text) => {
                    let applied = self
                        .shell
                        .tabs_mut()
                        .iter_mut()
                        .find(|t| t.path() == Some(formatted.path.as_path()))
                        .and_then(|t| t.buffer_mut())
                        .filter(|b| b.revision() == formatted.revision)
                        .map(|buffer| {
                            if buffer.text() != text.as_str() {
                                let len = buffer.text().len();
                                buffer.replace_range(0..len, &text);
                            }
                        })
                        .is_some();
                    if applied {
                        self.invalidate_main();
                    } else {
                        self.show_global_notice_in(
                            crate::ui::notifications::Category::Automation,
                            mochi_i18n::pick(
                                "文档在格式化期间被修改，已放弃格式化结果",
                                "Document changed during formatting; result discarded",
                            ),
                        );
                    }
                }
                Err(error) => self.show_global_error_in(
                    crate::ui::notifications::Category::Automation,
                    if mochi_i18n::is_english() {
                        format!("Formatting failed: {error}")
                    } else {
                        format!("格式化失败：{error}")
                    },
                ),
            }
        }
    }

    fn plugin_poll_workflow_runs(&mut self, host: &PluginHost) {
        if !host.wants("workflow.runCompleted") {
            return;
        }
        if self
            .plugins
            .ext
            .workflow_polled
            .is_some_and(|at| at.elapsed() < WORKFLOW_POLL)
        {
            return;
        }
        self.plugins.ext.workflow_polled = Some(Instant::now());
        let Some(store) = self.workflows.store.as_ref() else {
            return;
        };
        let since = *self
            .plugins
            .ext
            .workflow_seen
            .get_or_insert_with(mochi_core::workflows::now);
        let Ok(runs) = store.finished_after(since) else {
            return;
        };
        for run in runs {
            if let Some(finished) = run.finished_at {
                self.plugins.ext.workflow_seen = Some(finished.max(since));
            }
            host.emit(
                "workflow.runCompleted",
                json!({ "workflowId": run.workflow_id, "runId": run.id, "status": run.status }),
            );
        }
    }

    /// 打开工作区后为工作流引擎登记插件节点执行器。
    pub(super) fn register_plugin_workflow_nodes(&self, host: &PluginHost, root: &Path) {
        let host = host.downgrade();
        mochi_core::workflows::plugin_nodes::register(
            root,
            Arc::new(move |node, input, config, run_id| {
                let host = host.upgrade().ok_or(mochi_i18n::pick(
                    "插件宿主已停止",
                    "Plugin host has stopped",
                ))?;
                let (plugin, id) = mochi_plugin_host::ai_workflow::parse_provider(node)
                    .ok_or_else(|| {
                        if mochi_i18n::is_english() {
                            format!("Plugin node must use plugin:<plugin-id>/<node-id>: {node}")
                        } else {
                            format!("插件节点应写作 plugin:<插件 id>/<节点 id>：{node}")
                        }
                    })?;
                host.call_service(
                    &plugin,
                    "workflow.node",
                    &id,
                    json!({ "input": input, "config": config, "runId": run_id }),
                    Duration::from_secs(120),
                )
            }),
        );
    }

    /// 内置查看器不支持的文件：有插件预览提供者时在主区域绘制它返回的只读视图，返回是否已绘制。
    pub(super) fn paint_plugin_preview(&mut self, path: &Path, area: Rect, p: &Palette) -> bool {
        let Some(host) = self.plugin_host().cloned() else {
            return false;
        };
        let extension = match path.extension() {
            Some(e) => format!(".{}", e.to_string_lossy().to_ascii_lowercase()),
            None => return false,
        };
        let Some(provider) = host.service_providers("preview").into_iter().find(|s| {
            s.contribution["extensions"].as_array().is_some_and(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .any(|e| e.eq_ignore_ascii_case(&extension))
            })
        }) else {
            return false;
        };
        let previews = &mut self.plugins.ext.previews;
        if !previews.contains_key(path) {
            let (tx, rx) = channel();
            let file = path.to_path_buf();
            let hwnd_raw = self.hwnd_raw;
            work_pool::interactive()
                .spawn(move || {
                    let content = std::fs::read(&file)
                        .map(|bytes| {
                            String::from_utf8_lossy(&bytes[..bytes.len().min(1 << 20)]).into_owned()
                        })
                        .unwrap_or_default();
                    let _ = tx.send(host.call_service(
                        &provider.plugin,
                        "preview",
                        &provider.id,
                        json!({ "path": file, "content": content }),
                        Duration::from_secs(10),
                    ));
                    if hwnd_raw != 0 {
                        // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
                        unsafe {
                            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                                Some(windows::Win32::Foundation::HWND(hwnd_raw as *mut _)),
                                platform::WM_APP_PLUGINS,
                                windows::Win32::Foundation::WPARAM(0),
                                windows::Win32::Foundation::LPARAM(0),
                            );
                        }
                    }
                })
                .expect("submit worker task");
            previews.insert(path.to_path_buf(), Preview::Loading(rx));
        }
        if let Some(Preview::Loading(rx)) = previews.get(path) {
            if let Ok(result) = rx.try_recv() {
                previews.insert(path.to_path_buf(), Preview::Ready(result));
            }
        }
        match previews.get(path) {
            Some(Preview::Ready(Ok(tree))) => {
                let tree = tree.clone();
                let state = serde_json::Map::new();
                let mut fields = HashMap::new();
                let mut ui = crate::ui::plugin_view::Interaction {
                    state: &state,
                    fields: &mut fields,
                    focused: None,
                };
                let inner = Rect::new(
                    area.left + 24.0,
                    area.top + 16.0,
                    area.right - 24.0,
                    area.bottom,
                );
                crate::ui::plugin_view::paint(&mut self.list, inner, &tree, 0.0, p, &mut ui);
            }
            Some(Preview::Ready(Err(error))) => crate::view::placeholder(
                &mut self.list,
                area,
                &if mochi_i18n::is_english() {
                    format!("Plugin preview failed: {error}")
                } else {
                    format!("插件预览失败：{error}")
                },
                p,
            ),
            _ => crate::view::placeholder(
                &mut self.list,
                area,
                mochi_i18n::text("app.plugins.preview_loading"),
                p,
            ),
        }
        true
    }

    /// 文件变化或插件重载后丢弃缓存的预览。
    pub(super) fn forget_plugin_preview(&mut self, path: Option<&Path>) {
        match path {
            Some(path) => {
                self.plugins.ext.previews.remove(path);
            }
            None => self.plugins.ext.previews.clear(),
        }
    }

    /// 应用内提示显示前经过插件的 `notification.willShow`；返回 `None` 表示被取消。
    pub(super) fn plugin_filter_notification(
        &self,
        message: String,
        level: &str,
    ) -> Option<String> {
        let Some(host) = self.plugin_host() else {
            return Some(message);
        };
        if !host.has_interceptors("notification.willShow") {
            return Some(message);
        }
        let outcome = host.filter(
            "notification.willShow",
            json!({ "message": message, "level": level, "source": "app" }),
        );
        if outcome.cancelled.is_some() {
            return None;
        }
        Some(
            outcome.payload["message"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or(message),
        )
    }
}

/// 全局搜索前经过 `search.willQuery`；返回（可能被改写的）查询。
pub(super) fn plugin_rewrite_query(host: Option<&PluginHost>, query: String) -> String {
    let Some(host) = host.filter(|h| h.has_interceptors("search.willQuery")) else {
        return query;
    };
    let outcome = host.filter(
        "search.willQuery",
        json!({ "query": query, "scope": "workspace" }),
    );
    outcome.payload["query"]
        .as_str()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_owned)
        .unwrap_or(query)
}

/// 在搜索线程上调用插件搜索提供器（每个最多 3 秒），把指向工作区文件的结果并入搜索结果。
pub(super) fn plugin_search_groups(
    host: &PluginHost,
    root: &Path,
    query: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> Vec<mochi_core::search::SearchFileGroup> {
    let mut groups = Vec::new();
    for provider in host.service_providers("search") {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let Ok(Value::Array(items)) = host.call_service(
            &provider.plugin,
            "search",
            &provider.id,
            json!({ "query": query, "limit": 50 }),
            Duration::from_secs(3),
        ) else {
            continue;
        };
        for item in items.into_iter().take(50) {
            let Some(rel) = item["path"].as_str().filter(|p| !p.is_empty()) else {
                continue;
            };
            let path = root.join(rel);
            // 只接受工作区内的文件。
            let Ok(canonical) = path.canonicalize() else {
                continue;
            };
            if !root.canonicalize().is_ok_and(|r| canonical.starts_with(r)) {
                continue;
            }
            let rel_path = rel.replace(std::path::MAIN_SEPARATOR, "/");
            let title = item["title"].as_str().unwrap_or(&rel_path).to_owned();
            let detail = item["detail"].as_str().unwrap_or("").to_owned();
            let line = item["line"].as_u64().unwrap_or(1).max(1) as u32;
            let path_text = path.to_string_lossy().into_owned();
            groups.push(mochi_core::search::SearchFileGroup {
                path: path_text.clone(),
                title: format!(
                    "{title}（{}）",
                    if provider.title.is_empty() {
                        &provider.plugin
                    } else {
                        &provider.title
                    }
                ),
                rel_path,
                score: 0.0,
                match_count: 1,
                title_matched: false,
                mtime_ms: 0,
                matches: vec![mochi_core::search::SearchResultLine {
                    id: format!("plugin:{}:{}:{}", provider.plugin, path_text, line),
                    path: path_text,
                    line,
                    content: detail,
                    score: 0.0,
                    match_start: 0,
                    match_end: 0,
                    spans: Vec::new(),
                    match_text: String::new(),
                    occurrence: 0,
                    base_location: None,
                    image_ocr_location: None,
                }],
            });
        }
    }
    groups
}

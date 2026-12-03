//! 安全 2.0：用户撤销的权限、细粒度能力范围、资源预算与审计记录。
//!
//! 所有检查都在宿主侧完成，插件、AI 子任务（`ai.run`）和跨插件调用走的是同一条
//! [`HostShared::gated_tool_call`]，因此不能借 AI 工具或其他插件绕开。
use super::*;
use std::io::Write as _;
use std::time::Instant;

const BUDGET_WINDOW: Duration = Duration::from_secs(60);
/// 每分钟原生工具调用上限。
pub const TOOL_CALLS_PER_MINUTE: u32 = 600;
/// 每分钟网络请求上限。
pub const FETCHES_PER_MINUTE: u32 = 120;
/// 每分钟网络下载字节上限。
pub const FETCH_BYTES_PER_MINUTE: u64 = 64 * 1024 * 1024;
/// 每分钟 `ai.run` 次数上限。
pub const AI_RUNS_PER_MINUTE: u32 = 6;
const AUDIT_ROTATE_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Copy)]
pub(super) enum Budget {
    ToolCall,
    Fetch,
    FetchBytes(u64),
    AiRun,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Usage {
    window: Option<Instant>,
    tool_calls: u32,
    fetches: u32,
    fetch_bytes: u64,
    ai_runs: u32,
}

/// 一个插件当前统计窗口内的资源使用量。
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageReport {
    pub tool_calls: u32,
    pub fetches: u32,
    pub fetch_bytes: u64,
    pub ai_runs: u32,
    pub cpu_ms: u64,
}

/// 工具参数中表示工作区路径的字段。
const PATH_KEYS: &[&str] = &[
    "path",
    "oldPath",
    "newPath",
    "parentPath",
    "targetPath",
    "sourcePath",
    "destination",
    "directory",
    "folder",
    "file",
];

impl HostShared {
    /// 插件声明了该权限，且用户没有撤销。
    pub(super) fn granted(&self, id: &str, permission: &Permission) -> bool {
        self.with_registry(|r| r.plugins.get(id).is_some_and(|p| p.has(permission)))
    }

    pub(super) fn require(&self, meta: &PluginMeta, permission: &Permission) -> Result<(), String> {
        if !meta.manifest.has_permission(permission) {
            return Err(if crate::is_en() {
                format!(
                    "Plugin lacks permission {}; declare it in manifest.json permissions",
                    permission.wire()
                )
            } else {
                format!(
                    "插件缺少权限 {}，请在 manifest.json 的 permissions 中声明",
                    permission.wire()
                )
            });
        }
        if !self.granted(&meta.id, permission) {
            return Err(if crate::is_en() {
                format!(
                    "User revoked plugin permission {} on this device",
                    permission.wire()
                )
            } else {
                format!("用户已在本机撤销插件的 {} 权限", permission.wire())
            });
        }
        Ok(())
    }

    /// 计入资源预算；超过时拒绝本次调用。
    pub(super) fn charge(&self, id: &str, budget: Budget) -> Result<(), String> {
        let mut usage = self.usage.lock().unwrap_or_else(|e| e.into_inner());
        let entry = usage.entry(id.to_owned()).or_default();
        if entry
            .window
            .is_none_or(|start| start.elapsed() >= BUDGET_WINDOW)
        {
            *entry = Usage {
                window: Some(Instant::now()),
                ..Usage::default()
            };
        }
        let exceeded = match budget {
            Budget::ToolCall => {
                entry.tool_calls += 1;
                (entry.tool_calls > TOOL_CALLS_PER_MINUTE).then(|| {
                    if crate::is_en() {
                        format!("At most {TOOL_CALLS_PER_MINUTE} native tool calls per minute")
                    } else {
                        format!("每分钟最多 {TOOL_CALLS_PER_MINUTE} 次原生工具调用")
                    }
                })
            }
            Budget::Fetch => {
                entry.fetches += 1;
                if entry.fetches > FETCHES_PER_MINUTE {
                    Some(if crate::is_en() {
                        format!("At most {FETCHES_PER_MINUTE} network requests per minute")
                    } else {
                        format!("每分钟最多 {FETCHES_PER_MINUTE} 次网络请求")
                    })
                } else if entry.fetch_bytes > FETCH_BYTES_PER_MINUTE {
                    Some(if crate::is_en() {
                        format!(
                            "At most {} MiB downloaded per minute",
                            FETCH_BYTES_PER_MINUTE / 1024 / 1024
                        )
                    } else {
                        format!(
                            "每分钟最多下载 {} MiB",
                            FETCH_BYTES_PER_MINUTE / 1024 / 1024
                        )
                    })
                } else {
                    None
                }
            }
            Budget::FetchBytes(bytes) => {
                entry.fetch_bytes = entry.fetch_bytes.saturating_add(bytes);
                None
            }
            Budget::AiRun => {
                entry.ai_runs += 1;
                (entry.ai_runs > AI_RUNS_PER_MINUTE).then(|| {
                    if crate::is_en() {
                        format!("At most {AI_RUNS_PER_MINUTE} ai.run calls per minute")
                    } else {
                        format!("每分钟最多 {AI_RUNS_PER_MINUTE} 次 ai.run")
                    }
                })
            }
        };
        match exceeded {
            Some(limit) => Err(if crate::is_en() {
                format!("Resource budget exceeded: {limit}; try again later")
            } else {
                format!("超出资源预算：{limit}，请稍后再试")
            }),
            None => Ok(()),
        }
    }

    pub(super) fn usage_report(&self, id: &str) -> UsageReport {
        let usage = self
            .usage
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .filter(|u| u.window.is_some_and(|w| w.elapsed() < BUDGET_WINDOW))
            .cloned()
            .unwrap_or_default();
        UsageReport {
            tool_calls: usage.tool_calls,
            fetches: usage.fetches,
            fetch_bytes: usage.fetch_bytes,
            ai_runs: usage.ai_runs,
            cpu_ms: self.with_registry(|r| r.plugins.get(id).map(|p| p.cpu_us / 1000).unwrap_or(0)),
        }
    }

    /// 追加一条审计记录（`<工作区>/.mochi/plugin-data/<id>/audit.jsonl`，超过 512 KiB 轮转一次）。
    pub(super) fn audit(&self, id: &str, action: &str, detail: Value, result: Result<(), &str>) {
        let dir = crate::storage::data_dir(&self.root, id);
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let path = dir.join("audit.jsonl");
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > AUDIT_ROTATE_BYTES) {
            let _ = std::fs::rename(&path, dir.join("audit.1.jsonl"));
        }
        let mut line = json!({
            "at": mochi_core::jstime::now_millis(),
            "action": action,
            "ok": result.is_ok(),
            "detail": detail,
        });
        if let Err(error) = result {
            line["error"] =
                Value::String(mochi_core::text_util::truncate_chars(error, 500).to_owned());
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            let _ = writeln!(file, "{line}");
        }
    }

    pub(super) fn audit_log(&self, id: &str, limit: usize) -> Vec<Value> {
        let path = crate::storage::data_dir(&self.root, id).join("audit.jsonl");
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let mut lines: Vec<Value> = text
            .lines()
            .rev()
            .take(limit.clamp(1, 1000))
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        lines.reverse();
        lines
    }

    /// 工作区相对路径（正斜杠）；越出工作区的路径原样返回，由范围检查拒绝。
    fn scoped_path(&self, raw: &str) -> String {
        let normalized = mochi_core::paths::to_forward_slashes(raw);
        let root = mochi_core::paths::to_forward_slashes(&self.root.to_string_lossy());
        let root = root.trim_end_matches('/');
        normalized
            .strip_prefix(root)
            .map(|rest| rest.trim_start_matches('/').to_owned())
            .unwrap_or(normalized)
    }

    /// 能力范围检查：清单 `capabilities` 收窄了该权限时，工具参数中的每个路径都必须落在范围内。
    fn check_scopes(
        &self,
        meta: &PluginMeta,
        name: &str,
        permission: &Permission,
        args: &Value,
    ) -> Result<(), String> {
        let Some(scopes) = meta.manifest.capabilities.get(permission.wire()) else {
            return Ok(());
        };
        if *permission == Permission::Network {
            let host = args
                .get("url")
                .and_then(Value::as_str)
                .and_then(|u| url::Url::parse(u).ok())
                .and_then(|u| u.host_str().map(str::to_owned));
            return match host {
                Some(host) if mochi_core::plugins::scope_allows_host(scopes, &host) => Ok(()),
                Some(host) => Err(if crate::is_en() {
                    format!("Host {host} is outside capabilities.network scope")
                } else {
                    format!("网络范围不包含 {host}（capabilities.network）")
                }),
                None => Err(if crate::is_en() {
                    format!("Tool {name} has no inspectable url; restricted network capability only allows declared hosts")
                } else {
                    format!("工具 {name} 没有可检查的 url；network 权限受 capabilities 限制时只能访问声明的域名")
                }),
            };
        }
        let mut paths = Vec::new();
        if let Some(object) = args.as_object() {
            for key in PATH_KEYS {
                if let Some(value) = object.get(*key).and_then(Value::as_str) {
                    paths.push(value.to_owned());
                }
            }
            if let Some(list) = object.get("paths").and_then(Value::as_array) {
                paths.extend(list.iter().filter_map(Value::as_str).map(str::to_owned));
            }
        }
        if paths.is_empty() {
            return Err(if crate::is_en() {
                format!("Tool {name} did not specify a path; scoped {} capability requires a path within scope", permission.wire())
            } else {
                format!(
                    "工具 {name} 没有指定路径；{} 受 capabilities 限制时必须在范围内的路径上操作",
                    permission.wire()
                )
            });
        }
        for raw in paths {
            let relative = self.scoped_path(&raw);
            if relative.split('/').any(|part| part == "..")
                || !mochi_core::plugins::scope_allows_path(scopes, &relative)
            {
                return Err(if crate::is_en() {
                    format!(
                        "Path {raw} is outside plugin {} scope (capabilities: {})",
                        permission.wire(),
                        scopes.join(", ")
                    )
                } else {
                    format!(
                        "路径 {raw} 不在插件的 {} 范围内（capabilities：{}）",
                        permission.wire(),
                        scopes.join("、")
                    )
                });
            }
        }
        Ok(())
    }

    /// 插件、插件发起的 AI 子任务共用的原生工具入口：拒绝名单、权限（含委托链）、
    /// 能力范围、预算与审计。
    pub(super) fn gated_tool_call(
        self: &Arc<Self>,
        meta: &PluginMeta,
        name: &str,
        tool_args: &Value,
    ) -> Result<Value, String> {
        let result = (|| {
            if !tool_args.is_object() {
                return Err(crate::tr(
                    "工具参数必须是对象",
                    "Tool arguments must be a JSON object",
                )
                .to_owned());
            }
            if catalog::DENIED_TOOLS.contains(&name) || name.starts_with("plugin__") {
                return Err(if crate::is_en() {
                    format!("Plugins cannot call tool {name}")
                } else {
                    format!("插件不能调用工具 {name}")
                });
            }
            let actions = self
                .services
                .tool_required_actions(name, tool_args)
                .ok_or_else(|| {
                    if crate::is_en() {
                        format!("Unknown or unsupported host tool {name}")
                    } else {
                        format!("未知或当前宿主不支持的工具 {name}")
                    }
                })?;
            for action in actions {
                let permission = permission_for_action(action);
                self.require_effective(meta, &permission).map_err(|e| {
                    if crate::is_en() {
                        format!("{e} (tool {name} requires {})", action.to_wire())
                    } else {
                        format!("{e}（工具 {name} 需要 {}）", action.to_wire())
                    }
                })?;
                self.check_scopes(meta, name, &permission, tool_args)?;
            }
            self.charge(&meta.id, Budget::ToolCall)?;
            self.services.call_tool(name, tool_args)
        })();
        self.audit(
            &meta.id,
            "tools.call",
            json!({ "tool": name, "args": summarize(tool_args) }),
            result.as_ref().map(|_| ()).map_err(String::as_str),
        );
        if let Ok(value) = &result {
            crate::ai_workflow::tool_effects(name, tool_args, value, |event, payload| {
                self.emit(event, payload, Some(&meta.id))
            });
        }
        result
    }

    pub(super) fn gated_fetch(&self, meta: &PluginMeta, args: &Value) -> Result<Value, String> {
        let url = args.get("url").and_then(Value::as_str).unwrap_or("");
        let host = url::Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_default();
        let result = (|| {
            if let Some(scopes) = meta.manifest.capabilities.get("network") {
                if !mochi_core::plugins::scope_allows_host(scopes, &host) {
                    return Err(if crate::is_en() {
                        format!(
                            "Host {host} is outside capabilities.network ({})",
                            scopes.join(", ")
                        )
                    } else {
                        format!(
                            "网络范围不包含 {host}（capabilities.network：{}）",
                            scopes.join("、")
                        )
                    });
                }
            }
            self.charge(&meta.id, Budget::Fetch)?;
            let response = super::net::fetch(args)?;
            let bytes = response
                .get("body")
                .and_then(Value::as_str)
                .map(|b| b.len() as u64)
                .unwrap_or(0);
            let _ = self.charge(&meta.id, Budget::FetchBytes(bytes));
            Ok(response)
        })();
        self.audit(
            &meta.id,
            "net.fetch",
            json!({
                "host": host,
                "method": args.get("method").and_then(Value::as_str).unwrap_or("GET"),
                "status": result.as_ref().ok().and_then(|r| r.get("status").cloned()),
            }),
            result.as_ref().map(|_| ()).map_err(String::as_str),
        );
        result
    }
}

/// 审计中只保留参数的形状：路径与短字符串原样，长文本记录长度。
fn summarize(args: &Value) -> Value {
    match args {
        Value::Object(map) => Value::Object(
            map.iter()
                .take(16)
                .map(|(k, v)| (k.clone(), summarize(v)))
                .collect(),
        ),
        Value::Array(items) => json!(if crate::is_en() {
            format!("[{} items]", items.len())
        } else {
            format!("[{} 项]", items.len())
        }),
        Value::String(text) if text.chars().count() > 160 => {
            json!(if crate::is_en() {
                format!("<{} chars>", text.chars().count())
            } else {
                format!("<{} 个字符>", text.chars().count())
            })
        }
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_summaries_hide_long_content() {
        let value = summarize(&json!({"path": "a.md", "content": "x".repeat(500), "list": [1, 2]}));
        assert_eq!(value["path"], "a.md");
        assert_eq!(value["content"], "<500 个字符>");
        assert_eq!(value["list"], "[2 项]");
    }
}

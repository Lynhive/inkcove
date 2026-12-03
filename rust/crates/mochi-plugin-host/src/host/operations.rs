use super::*;

impl HostShared {
    pub(super) fn op_inner(
        self: &Arc<Self>,
        meta: &PluginMeta,
        op: &str,
        args: Value,
        in_filter: bool,
    ) -> Result<Value, String> {
        let spec = catalog::op(op).ok_or_else(|| {
            if crate::is_en() {
                format!("Unknown host operation {op}")
            } else {
                format!("未知宿主操作 {op}")
            }
        })?;
        if in_filter && spec.blocked_in_filter {
            return Err(if crate::is_en() {
                format!("Cannot call {op} inside a filter: filters must perform fast, pure data transformations")
            } else {
                format!("拦截器中不能调用 {op}：拦截器应只做快速的纯数据变换")
            });
        }
        match spec.stability {
            catalog::Stability::Proposed(proposal)
                if !meta
                    .manifest
                    .enabled_api_proposals
                    .iter()
                    .any(|p| p == proposal) =>
            {
                return Err(if crate::is_en() {
                    format!("{op} is a proposed API; enable \"{proposal}\" in manifest.json enabledApiProposals")
                } else {
                    format!("{op} 是实验性 API，需要在 manifest.json 的 enabledApiProposals 中启用 \"{proposal}\"")
                });
            }
            _ => {}
        }
        if let Some(permission) = &spec.permission {
            if let Err(error) = self.require_effective(meta, permission) {
                self.audit(&meta.id, "denied", json!({ "op": op }), Err(&error));
                return Err(error);
            }
        }
        let id = meta.id.as_str();
        let str_arg = |key: &str| -> Result<String, String> {
            args.get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| {
                    if crate::is_en() {
                        format!("{op} requires string parameter {key}")
                    } else {
                        format!("{op} 缺少字符串参数 {key}")
                    }
                })
        };
        match op {
            "events.subscribe" => {
                let name = str_arg("name")?;
                validate_pattern(&name)?;
                self.with_registry(|r| {
                    r.subscriptions
                        .entry(id.to_owned())
                        .or_default()
                        .insert(name);
                });
                Ok(Value::Null)
            }
            "events.unsubscribe" => {
                let name = str_arg("name")?;
                self.with_registry(|r| {
                    if let Some(set) = r.subscriptions.get_mut(id) {
                        set.remove(&name);
                    }
                });
                Ok(Value::Null)
            }
            "events.emit" => {
                let name = str_arg("name")?;
                let prefix = format!("{id}.");
                if !name.starts_with(&prefix) || name.len() == prefix.len() {
                    return Err(if crate::is_en() {
                        format!("Custom events must start with {prefix}")
                    } else {
                        format!("自定义事件必须以 {prefix} 开头")
                    });
                }
                if RESERVED_NAMESPACES
                    .iter()
                    .any(|ns| name.split('.').next() == Some(*ns))
                    || catalog::hook(&name).is_some()
                {
                    return Err(crate::tr("不能伪造宿主事件", "Cannot spoof host events").into());
                }
                let payload = args.get("payload").cloned().unwrap_or(Value::Null);
                if payload.to_string().len() > 1024 * 1024 {
                    return Err(
                        crate::tr("事件载荷超过 1 MiB", "Event payload exceeds 1 MiB").into(),
                    );
                }
                self.emit(&name, payload, Some(id));
                Ok(Value::Null)
            }
            "hooks.intercept" => {
                let name = str_arg("name")?;
                let hook = catalog::hook(&name)
                    .filter(|h| h.kind == HookKind::Filter)
                    .ok_or_else(|| {
                        if crate::is_en() {
                            format!("{name} is not an interceptable hook")
                        } else {
                            format!("{name} 不是可拦截的钩子")
                        }
                    })?;
                if let Some(permission) = &hook.permission {
                    self.require_effective(meta, permission)?;
                }
                let priority = args
                    .get("priority")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    .clamp(-1000, 1000) as i32;
                let mut phases: Vec<String> = args
                    .get("phases")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_else(|| vec!["before".to_owned()]);
                phases.retain(|p| matches!(p.as_str(), "before" | "after" | "around"));
                if phases.iter().any(|p| p == "around")
                    && !meta
                        .manifest
                        .enabled_api_proposals
                        .iter()
                        .any(|p| p == "hooksAround")
                {
                    return Err(crate::tr("around 中间件是实验性 API，需要在 enabledApiProposals 中启用 \"hooksAround\"", "around middleware is a proposed API; enable \"hooksAround\" in enabledApiProposals").into());
                }
                self.with_registry(|r| {
                    r.interceptors
                        .retain(|i| !(i.plugin == id && i.hook == name));
                    r.interceptors.push(Interceptor {
                        hook: name,
                        plugin: id.to_owned(),
                        priority,
                        phases,
                    });
                    r.bump();
                });
                Ok(Value::Null)
            }
            "hooks.release" => {
                let name = str_arg("name")?;
                self.with_registry(|r| {
                    r.interceptors
                        .retain(|i| !(i.plugin == id && i.hook == name))
                });
                Ok(Value::Null)
            }
            "commands.register" => {
                let command = str_arg("id")?;
                if !command.starts_with(&format!("{id}.")) {
                    return Err(if crate::is_en() {
                        format!("Command ID must start with {id}.")
                    } else {
                        format!("命令 ID 必须以 {id}. 开头")
                    });
                }
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                self.with_registry(|r| -> Result<(), String> {
                    if let Some(entry) = r.commands.iter_mut().find(|c| c.id == command) {
                        if entry.plugin != id {
                            return Err(crate::tr(
                                "命令 ID 已被其他插件占用",
                                "Command ID is already claimed by another plugin",
                            )
                            .into());
                        }
                        entry.registered = true;
                    } else {
                        if title.trim().is_empty() {
                            return Err(crate::tr(
                                "未在清单中声明的命令需要提供 title",
                                "Commands not declared in manifest must provide a title",
                            )
                            .into());
                        }
                        r.commands.push(CommandEntry {
                            id: command.clone(),
                            title,
                            category: args
                                .get("category")
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                                .unwrap_or_else(|| meta.manifest.name.clone()),
                            description: args
                                .get("description")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                            icon: String::new(),
                            plugin: id.to_owned(),
                            registered: true,
                            dynamic: true,
                            enablement: String::new(),
                        });
                    }
                    r.bump();
                    Ok(())
                })?;
                self.wake();
                Ok(Value::Null)
            }
            "commands.unregister" => {
                let command = str_arg("id")?;
                self.with_registry(|r| {
                    r.commands
                        .retain(|c| !(c.id == command && c.plugin == id && c.dynamic));
                    if let Some(c) = r
                        .commands
                        .iter_mut()
                        .find(|c| c.id == command && c.plugin == id)
                    {
                        c.registered = false;
                    }
                    r.bump();
                });
                Ok(Value::Null)
            }
            "commands.execute" => {
                let command = str_arg("id")?;
                let list = match args.get("args") {
                    Some(Value::Array(items)) => items.clone(),
                    _ => Vec::new(),
                };
                self.run_command(
                    &command,
                    list,
                    &format!("plugin:{id}"),
                    Some(COMMAND_WAIT),
                    Some(id),
                )
            }
            "commands.list" => Ok(self.with_registry(|r| {
                let mut list: Vec<Value> = catalog::BUILTIN_COMMANDS
                    .iter()
                    .map(|(c, t)| json!({"id": c, "title": t, "plugin": null}))
                    .collect();
                list.extend(
                    r.commands
                        .iter()
                        .map(|c| json!({"id": c.id, "title": c.title, "plugin": c.plugin})),
                );
                Value::Array(list)
            })),
            "ui.notify" => {
                let level = match args.get("level").and_then(Value::as_str) {
                    Some("warning") => "warning",
                    Some("error") => "error",
                    _ => "info",
                };
                let message = str_arg("message")?;
                self.notify(id, level, &message);
                Ok(Value::Null)
            }
            "ui.statusBar.set" => {
                let item = str_arg("id")?;
                let text: String = mochi_core::text_util::truncate_chars(
                    args.get("text").and_then(Value::as_str).unwrap_or(""),
                    80,
                )
                .to_owned();
                let command = args
                    .get("command")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let entry = StatusItem {
                    plugin: id.to_owned(),
                    id: item.clone(),
                    text,
                    tooltip: mochi_core::text_util::truncate_chars(
                        args.get("tooltip").and_then(Value::as_str).unwrap_or(""),
                        500,
                    )
                    .to_owned(),
                    command,
                    alignment: if args.get("alignment").and_then(Value::as_str) == Some("right") {
                        Alignment::Right
                    } else {
                        Alignment::Left
                    },
                    priority: args.get("priority").and_then(Value::as_i64).unwrap_or(0) as i32,
                    when: args
                        .get("when")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                };
                if !entry.when.is_empty() {
                    mochi_core::plugin_when::parse(&entry.when)?;
                }
                self.with_registry(|r| {
                    let count = r.status.iter().filter(|s| s.plugin == id).count();
                    match r.status.iter_mut().find(|s| s.plugin == id && s.id == item) {
                        Some(existing) => *existing = entry,
                        None if count >= 8 => {
                            return Err(crate::tr(
                                "每个插件最多 8 个状态栏条目",
                                "Each plugin may register at most 8 status bar items",
                            )
                            .to_owned())
                        }
                        None => r.status.push(entry),
                    }
                    r.status.sort_by(|a, b| b.priority.cmp(&a.priority));
                    r.bump();
                    Ok(())
                })?;
                self.wake();
                Ok(Value::Null)
            }
            "ui.statusBar.remove" => {
                let item = str_arg("id")?;
                self.with_registry(|r| {
                    r.status.retain(|s| !(s.plugin == id && s.id == item));
                    r.bump();
                });
                self.wake();
                Ok(Value::Null)
            }
            "ui.view.update" => {
                let view = str_arg("view")?;
                let tree = args.get("tree").cloned().unwrap_or(Value::Null);
                if tree.to_string().len() > VIEW_TREE_LIMIT {
                    return Err(if crate::is_en() {
                        format!("View tree exceeds {} KiB", VIEW_TREE_LIMIT / 1024)
                    } else {
                        format!("视图树超过 {} KiB", VIEW_TREE_LIMIT / 1024)
                    });
                }
                if !tree.is_object() {
                    return Err(crate::tr(
                        "视图树必须是对象节点",
                        "View tree root must be an object node",
                    )
                    .into());
                }
                self.with_registry(|r| {
                    let entry = r
                        .views
                        .iter_mut()
                        .find(|v| v.plugin == id && v.contribution.id == view)
                        .ok_or_else(|| {
                            if crate::is_en() {
                                format!("View {view} is not declared in manifest")
                            } else {
                                format!("清单中没有声明视图 {view}")
                            }
                        })?;
                    entry.tree = Some(tree);
                    entry.revision += 1;
                    entry.requested = false;
                    r.bump();
                    Ok::<(), String>(())
                })?;
                self.wake();
                Ok(Value::Null)
            }
            "ui.view.open" => {
                let view = str_arg("view")?;
                let known = self.with_registry(|r| {
                    r.views
                        .iter()
                        .any(|v| v.plugin == id && v.contribution.id == view)
                });
                if !known {
                    return Err(if crate::is_en() {
                        format!("View {view} is not declared in manifest")
                    } else {
                        format!("清单中没有声明视图 {view}")
                    });
                }
                self.post(UiRequest::OpenView {
                    plugin: id.to_owned(),
                    view,
                });
                Ok(Value::Null)
            }
            "ui.view.getState" => {
                let view = str_arg("view")?;
                self.with_registry(|r| {
                    r.views
                        .iter()
                        .find(|v| v.plugin == id && v.contribution.id == view)
                        .map(|v| Value::Object(v.state.clone()))
                        .ok_or_else(|| {
                            if crate::is_en() {
                                format!("View {view} is not declared in manifest")
                            } else {
                                format!("清单中没有声明视图 {view}")
                            }
                        })
                })
            }
            "ui.view.setState" => {
                let view = str_arg("view")?;
                let Some(patch) = args.get("state").and_then(Value::as_object).cloned() else {
                    return Err(crate::tr("state 必须是对象", "state must be a JSON object").into());
                };
                let replace = args.get("replace").and_then(Value::as_bool) == Some(true);
                self.with_registry(|r| {
                    let entry = r
                        .views
                        .iter_mut()
                        .find(|v| v.plugin == id && v.contribution.id == view)
                        .ok_or_else(|| {
                            if crate::is_en() {
                                format!("View {view} is not declared in manifest")
                            } else {
                                format!("清单中没有声明视图 {view}")
                            }
                        })?;
                    let mut next = if replace {
                        serde_json::Map::new()
                    } else {
                        entry.state.clone()
                    };
                    for (key, value) in patch {
                        if value.is_null() {
                            next.remove(&key);
                        } else {
                            next.insert(key, value);
                        }
                    }
                    if Value::Object(next.clone()).to_string().len() > VIEW_TREE_LIMIT {
                        return Err(if crate::is_en() {
                            format!("View state exceeds {} KiB", VIEW_TREE_LIMIT / 1024)
                        } else {
                            format!("视图状态超过 {} KiB", VIEW_TREE_LIMIT / 1024)
                        });
                    }
                    entry.state = next;
                    r.bump();
                    Ok::<(), String>(())
                })?;
                self.wake();
                Ok(Value::Null)
            }
            "ui.prompt" => {
                let kind = str_arg("kind")?;
                let options =
                    sanitize_prompt(&kind, args.get("options").cloned().unwrap_or(Value::Null))?;
                let ticket = self.prompt_ticket.fetch_add(1, Ordering::SeqCst) + 1;
                self.post(UiRequest::Prompt {
                    plugin: id.to_owned(),
                    ticket,
                    kind,
                    options,
                });
                Ok(json!(ticket))
            }
            "context.set" => {
                let key = str_arg("key")?;
                if key.is_empty()
                    || key.len() > 64
                    || !key
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
                {
                    return Err(crate::tr(
                        "上下文键只能包含字母、数字、. _ -，最长 64 个字符",
                        "Context keys may only contain letters, digits, ., _, - (max 64 chars)",
                    )
                    .into());
                }
                let full = if key.starts_with(&format!("{id}.")) {
                    key
                } else {
                    format!("{id}.{key}")
                };
                let value = args.get("value").cloned().unwrap_or(Value::Null);
                if value.to_string().len() > 16 * 1024 {
                    return Err(
                        crate::tr("上下文值超过 16 KiB", "Context value exceeds 16 KiB").into(),
                    );
                }
                let changed = self.with_registry(|r| {
                    let prefix = format!("{id}.");
                    let count = r
                        .plugin_context
                        .keys()
                        .filter(|k| k.starts_with(&prefix))
                        .count();
                    if value.is_null() {
                        if r.plugin_context.remove(&full).is_none() {
                            return Ok(false);
                        }
                    } else if r.plugin_context.get(&full) == Some(&value) {
                        return Ok(false);
                    } else if count >= 200 && !r.plugin_context.contains_key(&full) {
                        return Err(crate::tr(
                            "每个插件最多 200 个上下文键",
                            "Each plugin may set at most 200 context keys",
                        )
                        .to_owned());
                    } else {
                        r.plugin_context.insert(full, value);
                    }
                    r.bump();
                    Ok(true)
                })?;
                if changed {
                    self.wake();
                }
                Ok(Value::Null)
            }
            "context.get" => {
                let key = str_arg("key")?;
                Ok(self
                    .with_registry(|r| r.context_value(&key))
                    .unwrap_or(Value::Null))
            }
            "context.evaluate" => {
                let expression = str_arg("expression")?;
                mochi_core::plugin_when::parse(&expression)?;
                Ok(json!(self.with_registry(|r| r.when(&expression, &[]))))
            }
            "ui.openFile" => {
                let path = self.workspace_path(&str_arg("path")?)?;
                if !path.exists() {
                    return Err(if crate::is_en() {
                        format!("File not found: {}", path.display())
                    } else {
                        format!("文件不存在：{}", path.display())
                    });
                }
                self.post(UiRequest::OpenFile {
                    plugin: id.to_owned(),
                    path,
                });
                Ok(Value::Null)
            }
            "ui.insertText" => {
                let text = str_arg("text")?;
                if text.len() > 1024 * 1024 {
                    return Err(
                        crate::tr("插入文字超过 1 MiB", "Inserted text exceeds 1 MiB").into(),
                    );
                }
                self.post(UiRequest::InsertText {
                    plugin: id.to_owned(),
                    text,
                });
                Ok(Value::Null)
            }
            "tools.call" => {
                let name = str_arg("name")?;
                let tool_args = args.get("args").cloned().unwrap_or_else(|| json!({}));
                self.gated_tool_call(meta, &name, &tool_args)
            }
            "tools.list" => Ok(Value::Array(
                self.services
                    .tool_names()
                    .into_iter()
                    .filter(|n| !catalog::DENIED_TOOLS.contains(&n.as_str()))
                    .map(Value::String)
                    .collect(),
            )),
            "storage.get" => Storage::new(&self.root, id)
                .get(&str_arg("key")?)
                .map_err(|e| e.to_string()),
            "storage.set" => Storage::new(&self.root, id)
                .set(
                    &str_arg("key")?,
                    args.get("value").cloned().unwrap_or(Value::Null),
                )
                .map(|_| Value::Null)
                .map_err(|e| e.to_string()),
            "storage.delete" => Storage::new(&self.root, id)
                .set(&str_arg("key")?, Value::Null)
                .map(|_| Value::Null)
                .map_err(|e| e.to_string()),
            "storage.keys" => Storage::new(&self.root, id)
                .keys()
                .map(|k| json!(k))
                .map_err(|e| e.to_string()),
            "config.get" => {
                let config = Config::new(&self.root, &meta.manifest);
                match args.get("key").and_then(Value::as_str) {
                    Some(key) => config.get(key),
                    None => config.all().map(Value::Object),
                }
                .map_err(|e| e.to_string())
            }
            "config.set" => Config::new(&self.root, &meta.manifest)
                .set(
                    &str_arg("key")?,
                    args.get("value").cloned().unwrap_or(Value::Null),
                )
                .map(|_| Value::Null)
                .map_err(|e| e.to_string()),
            "net.fetch" => self.gated_fetch(meta, &args),
            "plugins.list" => Ok(self.with_registry(|r| {
                Value::Array(
                    r.plugins
                        .values()
                        .map(|p| {
                            json!({
                                "id": p.id, "name": p.name, "version": p.version,
                                "state": p.state, "development": p.development,
                            })
                        })
                        .collect(),
                )
            })),
            "plugins.invoke" => {
                let target = str_arg("id")?;
                if target == id {
                    return Err(crate::tr(
                        "调用自身导出请直接使用模块内函数",
                        "Call your own module functions directly instead of invoking self exports",
                    )
                    .into());
                }
                let method = str_arg("method")?;
                let list = args.get("args").cloned().unwrap_or_else(|| json!([]));
                let exported = self
                    .metas
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&target)
                    .map(|m| m.manifest.exports.clone());
                let result = match exported {
                    None => Err(if crate::is_en() {
                        format!("Plugin {target} not found")
                    } else {
                        format!("插件 {target} 不存在")
                    }),
                    Some(None) => {
                        Err(if crate::is_en() {
                            format!("Plugin {target} does not declare any exports in manifest")
                        } else {
                            format!("插件 {target} 没有在清单 exports 中开放任何函数，不能被其他插件调用")
                        })
                    }
                    Some(Some(list)) if !list.contains(&method) => Err(if crate::is_en() {
                        format!("Plugin {target} does not export {method} in manifest")
                    } else {
                        format!("插件 {target} 没有在清单 exports 中开放 {method}")
                    }),
                    Some(Some(_)) => {
                        let _delegation = self.delegate(&target, id);
                        self.dispatch_wait(
                            &target,
                            Kind::Invoke,
                            &method,
                            json!({ "args": list }),
                            RPC_WAIT,
                        )
                    }
                };
                self.audit(
                    id,
                    "plugins.invoke",
                    json!({ "target": target, "method": method }),
                    result.as_ref().map(|_| ()).map_err(String::as_str),
                );
                result
            }
            "hooks.next" => self.hooks_next(meta, &args),
            "services.register" | "services.unregister" => self.service_op(meta, op, &args),
            "ai.agents" => Ok(json!(self.plugin_agents())),
            "ai.run" => self.run_ai(meta, &args),
            "audit.list" => Ok(json!(self.audit_log(
                id,
                args.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize
            ))),
            "ai.registerTool" => {
                let name = str_arg("name")?;
                self.with_registry(|r| {
                    let entry = r
                        .ai_tools
                        .iter_mut()
                        .find(|t| t.plugin == id && t.contribution.name == name)
                        .ok_or_else(|| {
                            if crate::is_en() {
                                format!("{name} is not declared under manifest contributes.aiTools")
                            } else {
                                format!("清单 contributes.aiTools 中没有声明 {name}")
                            }
                        })?;
                    entry.registered = true;
                    r.bump();
                    Ok::<(), String>(())
                })?;
                Ok(Value::Null)
            }
            "module.read" | "asset.read" => {
                let relative = str_arg("path")?;
                read_package_file(&meta.directory, &relative, op == "module.read")
            }
            _ => Err(if crate::is_en() {
                format!("Host operation {op} is not implemented")
            } else {
                format!("宿主操作 {op} 尚未实现")
            }),
        }
    }
}

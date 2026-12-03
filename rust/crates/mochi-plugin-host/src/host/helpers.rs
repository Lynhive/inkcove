use super::*;

/// 对话框参数只保留宿主认识的字段，并限制长度与数量。
pub(super) fn sanitize_prompt(kind: &str, options: Value) -> Result<Value, String> {
    let clip = |value: Option<&Value>, max: usize| -> String {
        mochi_core::text_util::truncate_chars(value.and_then(Value::as_str).unwrap_or(""), max)
            .to_owned()
    };
    let text = |key: &str, max: usize| Value::String(clip(options.get(key), max));
    match kind {
        "input" => Ok(json!({
            "title": text("title", 120),
            "prompt": text("prompt", 500),
            "placeholder": text("placeholder", 200),
            "value": text("value", 10_000),
        })),
        "confirm" => Ok(json!({
            "title": text("title", 120),
            "message": text("message", 2000),
            "confirmLabel": text("confirmLabel", 40),
            "cancelLabel": text("cancelLabel", 40),
            "danger": options.get("danger").and_then(Value::as_bool).unwrap_or(false),
        })),
        "pick" => {
            let items = options
                .get("items")
                .and_then(Value::as_array)
                .ok_or(crate::tr(
                    "showQuickPick 需要 items 数组",
                    "showQuickPick requires an items array",
                ))?;
            if items.is_empty() {
                return Err(crate::tr(
                    "showQuickPick 的 items 不能为空",
                    "showQuickPick items cannot be empty",
                )
                .into());
            }
            let items: Vec<Value> = items
                .iter()
                .take(500)
                .map(|item| match item {
                    Value::String(_) => json!({ "label": clip(Some(item), 200) }),
                    other => json!({
                        "label": clip(other.get("label"), 200),
                        "description": clip(other.get("description"), 300),
                    }),
                })
                .collect();
            Ok(json!({ "placeholder": text("placeholder", 200), "items": items }))
        }
        _ => Err(if crate::is_en() {
            format!("Unknown dialog kind {kind}")
        } else {
            format!("未知对话框类型 {kind}")
        }),
    }
}

pub(super) fn validate_pattern(name: &str) -> Result<(), String> {
    let body = name.strip_suffix(".*").unwrap_or(name);
    if name == "*"
        || (!body.is_empty()
            && body.len() <= 128
            && body
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            && !body.contains('*'))
    {
        Ok(())
    } else {
        Err(if crate::is_en() {
            format!("Invalid event name or pattern: {name}")
        } else {
            format!("无效的事件名或模式：{name}")
        })
    }
}

/// 解析钩子载荷说明中以 `*` 标记的可修改字段。
pub(super) fn mutable_fields(spec: &str) -> Vec<String> {
    spec.split(',')
        .filter_map(|part| {
            let field = part.trim().split(':').next()?.trim();
            field.strip_prefix('*').map(str::to_owned)
        })
        .collect()
}

/// 只接受可修改字段、且类型与原值一致的修改；其余字段保持宿主原值。
pub(super) fn merge_payload(original: &Value, candidate: Value, mutable: &[String]) -> Value {
    let (Some(base), Value::Object(candidate)) = (original.as_object(), candidate) else {
        return original.clone();
    };
    let mut out = base.clone();
    for field in mutable {
        if let (Some(old), Some(new)) = (base.get(field), candidate.get(field)) {
            let same_type = std::mem::discriminant(old) == std::mem::discriminant(new)
                || old.is_null()
                || new.is_null();
            if same_type {
                out.insert(field.clone(), new.clone());
            }
        }
    }
    Value::Object(out)
}

pub(super) fn read_package_file(dir: &Path, relative: &str, module: bool) -> Result<Value, String> {
    let rel = Path::new(relative);
    if relative.is_empty()
        || rel.is_absolute()
        || rel
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(crate::tr(
            "只能读取插件包内的相对路径",
            "Only relative paths inside the plugin package may be read",
        )
        .into());
    }
    if module && !(relative.ends_with(".js") || relative.ends_with(".json")) {
        return Ok(Value::Null);
    }
    let canonical_dir = std::fs::canonicalize(dir).map_err(|e| e.to_string())?;
    let path = dir.join(rel);
    let Ok(sym_meta) = std::fs::symlink_metadata(&path) else {
        return Ok(Value::Null);
    };
    let canonical = match std::fs::canonicalize(&path) {
        Ok(c) => c,
        Err(_) => {
            if sym_meta.file_type().is_symlink() {
                return Err(crate::tr(
                    "不允许通过符号链接读取插件包外的文件",
                    "Symlinks escaping the plugin package are not allowed",
                )
                .into());
            }
            return Ok(Value::Null);
        }
    };
    if !canonical.starts_with(&canonical_dir) {
        return Err(crate::tr(
            "不允许通过符号链接读取插件包外的文件",
            "Symlinks escaping the plugin package are not allowed",
        )
        .into());
    }
    match std::fs::metadata(&canonical) {
        Ok(meta) if meta.is_file() => {
            if meta.len() > 4 * 1024 * 1024 {
                return Err(if crate::is_en() {
                    format!("{relative} exceeds 4 MiB")
                } else {
                    format!("{relative} 超过 4 MiB")
                });
            }
            std::fs::read_to_string(&canonical)
                .map(|s| Value::String(s.trim_start_matches('\u{feff}').to_owned()))
                .map_err(|e| e.to_string())
        }
        _ => Ok(Value::Null),
    }
}

/// 扫描插件源码中的弃用 API：`(文件, 行号, 旧写法, 替代写法)`。
pub(super) fn scan_deprecations(directory: &Path) -> Vec<(String, usize, String, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if out.len() >= 200 {
                return;
            }
            if path.is_dir() {
                let name = entry.file_name();
                if name != "node_modules" && name != ".git" && name != "test" && name != "tests" {
                    walk(&path, out);
                }
            } else if path.extension().is_some_and(|x| x == "js") {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(directory, &mut files);
    let mut out = Vec::new();
    for file in files {
        let Ok(source) = std::fs::read_to_string(&file) else {
            continue;
        };
        if source.len() > 4 * 1024 * 1024 {
            continue;
        }
        let relative = file
            .strip_prefix(directory)
            .map(|p| mochi_core::paths::to_forward_slashes(&p.to_string_lossy()))
            .unwrap_or_default();
        for (line, deprecation) in mochi_core::plugins::api::deprecated_usages(&source) {
            out.push((
                relative.clone(),
                line,
                deprecation.api.to_owned(),
                deprecation.replacement.to_owned(),
            ));
        }
    }
    out
}

pub(super) fn load_skills(manifest: &Manifest, directory: &Path) -> Vec<AiSkillEntry> {
    let tools: Vec<String> = manifest
        .contributes()
        .ai_tools
        .iter()
        .map(|t| mochi_core::plugins::ai_tool_name(&manifest.id, &t.name))
        .collect();
    manifest
        .contributes()
        .ai_skills
        .iter()
        .enumerate()
        .filter_map(|(i, skill)| {
            let raw = std::fs::read_to_string(directory.join(&skill.file)).ok()?;
            let raw = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n");
            let (front, body) = split_frontmatter(&raw);
            let field = |key: &str| {
                front.lines().find_map(|line| {
                    line.strip_prefix(key)
                        .and_then(|rest| rest.trim_start().strip_prefix(':'))
                        .map(|v| v.trim().trim_matches('"').to_owned())
                })
            };
            let name = Some(skill.name.clone())
                .filter(|s| !s.is_empty())
                .or_else(|| field("name"))
                .unwrap_or_else(|| {
                    if crate::is_en() {
                        format!("{} Plugin Guide", manifest.name)
                    } else {
                        format!("{} 插件指南", manifest.name)
                    }
                });
            let description = Some(skill.description.clone())
                .filter(|s| !s.is_empty())
                .or_else(|| field("description"))
                .unwrap_or_else(|| manifest.description.clone());
            Some(AiSkillEntry {
                plugin: manifest.id.clone(),
                id: format!("plugin:{}:{i}", manifest.id),
                name,
                description,
                body: body.trim().to_owned(),
                tools: tools.clone(),
            })
        })
        .collect()
}

pub(super) fn split_frontmatter(raw: &str) -> (&str, &str) {
    if raw.starts_with("---\n") {
        if let mochi_core::markdown_lite::FrontmatterBoundary::Closed {
            content_start,
            closing_start,
            ..
        } = mochi_core::markdown_lite::frontmatter_boundary(
            raw,
            mochi_core::markdown_lite::FrontmatterPolicy {
                closing: &["---"],
                ..mochi_core::markdown_lite::FrontmatterPolicy::markdown()
            },
        ) {
            if closing_start > content_start {
                let head = raw[content_start..closing_start]
                    .strip_suffix('\n')
                    .unwrap_or(&raw[content_start..closing_start]);
                let body_start = closing_start + "---".len();
                let body = raw[body_start..]
                    .strip_prefix('\n')
                    .unwrap_or(&raw[body_start..]);
                return (head, body);
            }
        }
    }

    // Preserve the legacy handling of non-line closers after the shared standard case.
    if let Some(rest) = raw.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            let body = &rest[end + 4..];
            return (&rest[..end], body.strip_prefix('\n').unwrap_or(body));
        }
    }
    ("", raw)
}

pub(super) fn dev_signature(dir: &Path) -> (u64, u64, u128) {
    fn walk(dir: &Path, acc: &mut (u64, u64, u128)) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                if entry.file_name() != "node_modules" && entry.file_name() != ".git" {
                    walk(&entry.path(), acc);
                }
            } else {
                acc.0 += 1;
                acc.1 += meta.len();
                if let Ok(modified) = meta.modified() {
                    let ns = modified
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_nanos())
                        .unwrap_or(0);
                    acc.2 = acc.2.max(ns);
                }
            }
        }
    }
    let mut acc = (0, 0, 0);
    walk(dir, &mut acc);
    acc
}

pub(super) fn spawn_watcher(host: Weak<HostShared>) {
    let _ = std::thread::Builder::new()
        .name("inkcove-plugin-dev-watch".into())
        .spawn(move || {
            let mut seen: HashMap<PathBuf, (u64, u64, u128)> = HashMap::new();
            loop {
                std::thread::sleep(Duration::from_millis(1500));
                let Some(host) = host.upgrade() else { return };
                if host.closing.load(Ordering::SeqCst) {
                    return;
                }
                for path in host.options.development_paths.clone() {
                    let signature = dev_signature(&path);
                    let previous = seen.insert(path.clone(), signature);
                    if previous.is_some_and(|p| p != signature) {
                        let id = mochi_core::plugins::read_manifest_dir(&path)
                            .map(|m| m.id)
                            .ok();
                        match id {
                            Some(id) => {
                                let _ = host.reload(&id);
                                host.with_registry(|r| {
                                    r.log(
                                        &id,
                                        LogLevel::Info,
                                        crate::tr(
                                            "检测到文件变化，已自动重新加载",
                                            "File change detected; automatically reloaded",
                                        ),
                                    )
                                });
                            }
                            None => host.with_registry(|r| {
                                r.log(
                                    "host",
                                    LogLevel::Error,
                                    if crate::is_en() {
                                        format!(
                                            "Invalid manifest.json at {}; reload skipped",
                                            path.display()
                                        )
                                    } else {
                                        format!(
                                            "{} 的 manifest.json 无效，暂不重新加载",
                                            path.display()
                                        )
                                    },
                                )
                            }),
                        }
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_merge_keeps_read_only_fields() {
        let original = json!({"path": "a.md", "content": "x"});
        let merged = merge_payload(
            &original,
            json!({"path": "evil.md", "content": "y"}),
            &mutable_fields("path: string, *content: string"),
        );
        assert_eq!(merged, json!({"path": "a.md", "content": "y"}));
        let typed = merge_payload(&original, json!({"content": 5}), &["content".into()]);
        assert_eq!(typed, original);
    }

    #[test]
    fn package_reads_stay_inside_plugin() {
        let _workspace = tempfile::tempdir().unwrap();
        let dir = _workspace.path().to_path_buf();
        assert!(read_package_file(&dir, "../x.js", true).is_err());
        assert!(read_package_file(&dir, "C:/x.js", true).is_err());
        assert_eq!(
            read_package_file(&dir, "missing-file.js", true).unwrap(),
            Value::Null
        );
    }

    #[test]
    fn package_reads_reject_symlink_escape() {
        let root = tempfile::tempdir().unwrap();
        let pkg_dir = root.path().join("pkg");
        let outside_dir = root.path().join("outside");
        std::fs::create_dir_all(&pkg_dir).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();
        let secret_file = outside_dir.join("secret.js");
        std::fs::write(&secret_file, "secret").unwrap();
        std::fs::write(pkg_dir.join("ok.js"), "ok").unwrap();

        assert_eq!(
            read_package_file(&pkg_dir, "ok.js", true).unwrap(),
            Value::String("ok".into())
        );

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&secret_file, pkg_dir.join("escape.js")).unwrap();
            assert!(read_package_file(&pkg_dir, "escape.js", true).is_err());
        }

        #[cfg(windows)]
        {
            let link_dir = pkg_dir.join("escape_dir");
            let status = std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &link_dir.to_string_lossy(),
                    &outside_dir.to_string_lossy(),
                ])
                .status()
                .unwrap();
            assert!(status.success(), "mklink /J failed");
            assert!(read_package_file(&pkg_dir, "escape_dir/secret.js", true).is_err());

            if std::os::windows::fs::symlink_file(&secret_file, pkg_dir.join("escape.js")).is_ok() {
                assert!(read_package_file(&pkg_dir, "escape.js", true).is_err());
            }
        }
    }

    #[test]
    fn event_patterns_are_validated() {
        assert!(validate_pattern("*").is_ok());
        assert!(validate_pattern("file.*").is_ok());
        assert!(validate_pattern("my.plugin.ready").is_ok());
        assert!(validate_pattern("a*b").is_err());
        assert!(validate_pattern("").is_err());
    }
}

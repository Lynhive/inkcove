//! 显式的工作区传输与 Git 同步，不经过 shell 拼接。
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};
const MAX_BYTES: u64 = 1024 * 1024 * 1024;
pub fn fingerprint(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
pub fn install_plugin(workspace: &Path, archive: &Path) -> Result<Value> {
    let svc = crate::plugins::PluginService::new(workspace);
    let directory_manifest = if archive.is_dir() {
        let manifest = validate_plugin_directory(&svc, archive)?;
        ensure_plugin_not_installed(&svc, &manifest.id)?;
        Some(manifest)
    } else {
        None
    };
    let temporary = if directory_manifest.is_some() {
        Some(TemporaryPluginPackage::new(archive)?)
    } else {
        None
    };
    let package = temporary
        .as_ref()
        .map_or(archive, |temporary| temporary.archive.as_path());
    let result = (|| {
        if directory_manifest.is_some() {
            svc.package_dir(archive, package)?;
        }
        inspect_archive(package)?;
        let mut zip = zip::ZipArchive::new(std::fs::File::open(package)?)?;
        let mut manifests = Vec::new();
        for i in 0..zip.len() {
            let name = zip.by_index(i)?.name().to_owned();
            if name == "manifest.json" || name.ends_with("/manifest.json") {
                manifests.push(name);
            }
        }
        ensure!(
            manifests.len() == 1,
            "插件包必须且只能包含一个 manifest.json"
        );
        let manifest: crate::plugins::Manifest =
            serde_json::from_reader(zip.by_name(&manifests[0])?.take(1024 * 1024))?;
        crate::plugins::validate_manifest(&manifest)?;
        if let Some(source_manifest) = &directory_manifest {
            ensure!(
                source_manifest.id == manifest.id,
                "打包期间插件 ID 发生变化，请重试"
            );
        }
        ensure_plugin_not_installed(&svc, &manifest.id)?;
        drop(zip);
        let installed = svc.install_zip(package)?;
        Ok(
            json!({"manifest":installed.manifest,"path":installed.directory,"enabled":installed.enabled}),
        )
    })();
    match temporary {
        None => result,
        Some(mut temporary) => {
            let directory = temporary.directory.clone();
            let cleanup = temporary.cleanup();
            match (result, cleanup) {
                (Ok(value), Ok(())) => Ok(value),
                (Err(error), Ok(())) => Err(error),
                (Ok(_), Err(error)) => Err(anyhow::anyhow!(
                    "插件已安装，但临时包清理失败（{}）：{error}",
                    directory.display()
                )),
                (Err(error), Err(cleanup_error)) => Err(anyhow::anyhow!(
                    "{error}；清理临时插件包失败（{}）：{cleanup_error}",
                    directory.display()
                )),
            }
        }
    }
}

fn ensure_plugin_not_installed(service: &crate::plugins::PluginService, id: &str) -> Result<()> {
    ensure!(
        !service
            .list()?
            .iter()
            .any(|plugin| plugin.manifest.id == id),
        "插件已安装，请先显式卸载旧版"
    );
    match std::fs::symlink_metadata(service.root().join(id)) {
        Ok(_) => anyhow::bail!("插件已安装，请先显式卸载旧版"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn validate_plugin_directory(
    service: &crate::plugins::PluginService,
    directory: &Path,
) -> Result<crate::plugins::Manifest> {
    ensure!(directory.is_dir(), "插件来源不是目录");
    let manifest_path = directory.join("manifest.json");
    ensure!(manifest_path.is_file(), "插件目录缺少根目录 manifest.json");
    let raw: Value = serde_json::from_slice(&std::fs::read(&manifest_path)?)?;
    let manifest = crate::plugins::read_manifest_dir(directory)?;
    if manifest.manifest_version == 2 && raw.get("ui").is_some() {
        anyhow::bail!("manifestVersion 2 的顶层 ui 字段无效，请改用 contributions.ui");
    }

    if let Some(main) = &manifest.main {
        ensure_plugin_file(directory, main, "插件入口文件")?;
    }
    if let Some(module) = &manifest.module {
        ensure_plugin_file(directory, module, "插件模块文件")?;
    }
    if let Some(tools) = &manifest.contributions.tools {
        ensure_plugin_file(directory, tools, "插件工具文件")?;
    }
    if manifest.icon.trim().ends_with(".svg") {
        ensure_plugin_file(directory, manifest.icon.trim(), "插件图标文件")?;
    }
    if let Some(contributes) = &manifest.contributes {
        for agent in &contributes.ai_agents {
            ensure_plugin_file(directory, &agent.instructions, "AI Agent 指令文件")?;
        }
        for skill in &contributes.ai_skills {
            ensure_plugin_file(directory, &skill.file, "AI Skill 文件")?;
        }
        for pack in &contributes.icon_packs {
            for icon in pack.icons.values() {
                ensure_plugin_file(directory, icon, "图标包资源文件")?;
            }
        }
    }

    let installed = crate::plugins::Installed {
        manifest: manifest.clone(),
        directory: directory.to_path_buf(),
        enabled: true,
    };
    service.load_ui(&installed)?;
    for contribution in &manifest.contributions.slots {
        service.load_slot_ui(&crate::plugins::RegisteredSlot {
            plugin: installed.clone(),
            contribution: contribution.clone(),
        })?;
    }
    Ok(manifest)
}

fn ensure_plugin_file(directory: &Path, relative: &str, description: &str) -> Result<()> {
    ensure!(
        !relative.is_empty()
            && !relative.contains(['\\', ':'])
            && relative.split('/').all(|part| {
                !part.is_empty() && !matches!(part, "." | "..") && !part.ends_with(['.', ' '])
            })
            && Path::new(relative)
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
        "插件资源路径无效：{relative}"
    );
    let root = directory.canonicalize()?;
    let path = directory.join(relative);
    ensure!(path.is_file(), "{description}不存在：{relative}");
    ensure!(
        path.canonicalize()?.starts_with(&root),
        "插件资源路径越界：{relative}"
    );
    Ok(())
}

struct TemporaryPluginPackage {
    directory: PathBuf,
    archive: PathBuf,
    active: bool,
}

impl TemporaryPluginPackage {
    fn new(source: &Path) -> Result<Self> {
        let source = source.canonicalize()?;
        let temporary_root = std::env::temp_dir().canonicalize()?;
        ensure!(
            !temporary_root.starts_with(&source),
            "系统临时目录位于插件源目录内，无法安全打包"
        );
        for _ in 0..16 {
            let directory = temporary_root.join(format!(
                ".mochi-plugin-install-{}",
                crate::paths::random_base36(16)
            ));
            match std::fs::create_dir(&directory) {
                Ok(()) => {
                    return Ok(Self {
                        archive: directory.join("plugin.zip"),
                        directory,
                        active: true,
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        anyhow::bail!("无法创建唯一的临时插件包目录")
    }

    fn cleanup(&mut self) -> Result<()> {
        std::fs::remove_dir_all(&self.directory).map_err(|error| {
            anyhow::anyhow!(
                "无法清理临时插件包目录 {}：{error}",
                self.directory.display()
            )
        })?;
        self.active = false;
        Ok(())
    }
}

impl Drop for TemporaryPluginPackage {
    fn drop(&mut self) {
        if self.active {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }
}
fn safe_entry(name: &str) -> Result<()> {
    let name = name.trim_end_matches('/');
    ensure!(
        !name.is_empty() && !name.contains(['\\', ':']) && !name.starts_with('/'),
        "ZIP 路径无效"
    );
    for p in name.split('/') {
        ensure!(
            !p.is_empty() && !matches!(p, "." | "..") && !p.ends_with(['.', ' ']),
            "ZIP 路径无效"
        );
        let stem = p.split('.').next().unwrap().to_ascii_lowercase();
        ensure!(
            ![
                "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7",
                "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8",
                "lpt9"
            ]
            .contains(&stem.as_str()),
            "ZIP 系统保留路径"
        );
    }
    Ok(())
}
pub fn inspect_archive(path: &Path) -> Result<Value> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let mut total = 0u64;
    let mut files = Vec::new();
    let mut names = std::collections::HashSet::new();
    ensure!(zip.len() <= 100_000, "压缩包条目过多");
    for i in 0..zip.len() {
        let f = zip.by_index(i)?;
        safe_entry(f.name())?;
        ensure!(
            names.insert(f.name().trim_end_matches('/').to_lowercase()),
            "ZIP 包含重复路径"
        );
        ensure!(
            f.enclosed_name().is_some() && !f.name().contains('\\'),
            "ZIP 路径无效"
        );
        ensure!(
            f.unix_mode().is_none_or(|m| m & 0o170000 != 0o120000),
            "不接受符号链接"
        );
        total = total.checked_add(f.size()).context("压缩包大小溢出")?;
        ensure!(total <= MAX_BYTES, "解压总量超过 1 GiB");
        files.push(json!({"path":f.name(),"bytes":f.size()}));
    }
    Ok(json!({"files":files,"totalBytes":total}))
}
pub fn export_workspace(root: &Path, destination: &Path) -> Result<Value> {
    let root = root.canonicalize()?;
    ensure!(!destination.exists(), "导出文件已存在");
    let parent = destination
        .parent()
        .context("缺少导出目录")?
        .canonicalize()?;
    ensure!(
        !parent.starts_with(&root),
        "导出目标必须在工作区外，避免把导出包递归打包"
    );
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let result = (|| {
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let mut pending = vec![root.clone()];
        let mut bytes = 0u64;
        let mut count = 0;
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(dir)? {
                let e = entry?;
                let p = e.path();
                let ty = e.file_type()?;
                ensure!(!ty.is_symlink(), "工作区包含符号链接，请单独处理映射目录");
                let relative = crate::paths::forward_slash_path(p.strip_prefix(&root)?);
                if relative == ".mochi/git" || relative == ".git" {
                    continue;
                }
                if ty.is_dir() {
                    zip.add_directory(format!("{relative}/"), options)?;
                    pending.push(p);
                    continue;
                }
                if !ty.is_file() {
                    continue;
                }
                let before = e.metadata()?;
                bytes = bytes.checked_add(before.len()).context("文件大小溢出")?;
                ensure!(bytes <= MAX_BYTES, "导出超过 1 GiB");
                ensure!(p.canonicalize()?.starts_with(&root), "文件路径越界");
                zip.start_file(relative, options)?;
                let copied = std::io::copy(
                    &mut std::fs::File::open(&p)?.take(before.len() + 1),
                    &mut zip,
                )?;
                ensure!(copied == before.len(), "导出期间文件大小变化");
                let after = std::fs::metadata(&p)?;
                ensure!(
                    before.len() == after.len() && before.modified()? == after.modified()?,
                    "导出期间文件发生变化，请重试"
                );
                count += 1;
            }
        }
        zip.finish()?;
        Ok(json!({"path":destination,"files":count,"bytes":bytes}))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(destination);
    }
    result
}
pub fn import_workspace(archive: &Path, destination: &Path) -> Result<Value> {
    inspect_archive(archive)?;
    ensure!(!destination.exists(), "导入目标必须是尚不存在的新目录");
    let parent = destination
        .parent()
        .context("目标缺少父目录")?
        .canonicalize()?;
    let staging = parent.join(format!(".mochi-import-{}", crate::paths::random_base36(16)));
    std::fs::create_dir(&staging)?;
    let result = (|| {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(archive)?)?;
        let mut total = 0u64;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i)?;
            safe_entry(f.name())?;
            ensure!(
                f.unix_mode().is_none_or(|m| m & 0o170000 != 0o120000),
                "不接受符号链接"
            );
            let relative = f.enclosed_name().context("ZIP 路径无效")?;
            let p = staging.join(relative);
            if f.is_dir() {
                std::fs::create_dir_all(p)?;
                continue;
            }
            std::fs::create_dir_all(p.parent().unwrap())?;
            let mut out = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(p)?;
            let copied = std::io::copy(&mut f.by_ref().take(MAX_BYTES - total + 1), &mut out)?;
            total = total.checked_add(copied).context("解压体积溢出")?;
            ensure!(total <= MAX_BYTES, "解压体积超过 1 GiB");
            out.flush()?;
        }
        std::fs::rename(&staging, destination)?;
        Ok(json!({"imported":true,"path":destination}))
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}
fn git(root: &Path, args: &[&str]) -> Result<String> {
    let svc = crate::git::GitService::new(root);
    ensure!(svc.is_valid(), "工作区版本库不可用，请先启用版本历史");
    let mut cmd = std::process::Command::new("git");
    cmd.arg("--git-dir")
        .arg(svc.git_dir_path())
        .arg("--work-tree")
        .arg(root)
        .args([
            "-c",
            "http.lowSpeedLimit=1000",
            "-c",
            "http.lowSpeedTime=20",
            "-c",
            "core.quotepath=false",
        ])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(root);
    #[cfg(windows)]
    {
        use mochi_platform::process::HiddenCommandExt;
        cmd.hide_window();
    }
    cmd.env(
        "GIT_SSH_COMMAND",
        "ssh -o BatchMode=yes -o ConnectTimeout=15",
    )
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().context("无法启动 Git，请安装 Git 后重试")?;
    fn collect(
        reader: impl Read + Send + 'static,
    ) -> std::thread::JoinHandle<std::io::Result<Vec<u8>>> {
        std::thread::spawn(move || {
            let mut r = reader;
            let mut result = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                let n = r.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                if result.len() < 1024 * 1024 {
                    let keep = n.min(1024 * 1024 - result.len());
                    result.extend_from_slice(&buf[..keep]);
                }
            }
            Ok(result)
        })
    }
    let stdout = collect(child.stdout.take().unwrap());
    let stderr = collect(child.stderr.take().unwrap());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("Git 操作超时，已终止；请重新查询同步状态");
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    };
    let output = stdout
        .join()
        .map_err(|_| anyhow::anyhow!("Git 输出线程中断"))??;
    let error = stderr
        .join()
        .map_err(|_| anyhow::anyhow!("Git 错误线程中断"))??;
    ensure!(
        status.success(),
        "Git 操作失败：{}",
        String::from_utf8_lossy(&error)
    );
    Ok(String::from_utf8_lossy(&output).into_owned())
}
pub fn sync(root: &Path, action: &str, data: &Value) -> Result<Value> {
    let remote = data["remote"].as_str().unwrap_or("origin");
    ensure!(
        !remote.starts_with('-')
            && remote
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-./".contains(c)),
        "remote 无效"
    );
    let branch = git(root, &["symbolic-ref", "--short", "HEAD"])?;
    let branch = branch.trim();
    let status = git(root, &["status", "--porcelain=v1"])?;
    if action == "status" {
        return Ok(
            json!({"branch":branch,"status":status,"conflicts":git(root,&["diff","--name-only","--diff-filter=U"])?}),
        );
    }
    if matches!(action, "fetch" | "pull" | "push") {
        ensure!(
            git(root, &["remote"])?.lines().any(|r| r == remote),
            "remote 必须是工作区已配置的远程名称"
        );
    }
    match action {
        "fetch" => {
            git(root, &["fetch", remote])?;
        }
        "pull" => {
            ensure!(status.is_empty(), "本地存在未提交更改，请先提交再同步");
            git(root, &["pull", "--no-rebase", "--no-edit", remote, branch])?;
        }
        "push" => {
            git(root, &["push", remote, branch])?;
        }
        "resolve" => {
            let raw = data["path"].as_str().context("缺少冲突 path")?;
            let path = root.join(raw).canonicalize()?;
            let root = root.canonicalize()?;
            ensure!(path.starts_with(&root), "冲突路径越界");
            let relative = crate::paths::forward_slash_path(path.strip_prefix(&root)?);
            let conflicts = git(&root, &["diff", "--name-only", "--diff-filter=U"])?;
            ensure!(
                conflicts.lines().any(|p| p == relative),
                "目标不是未解决的冲突"
            );
            match data["resolution"].as_str() {
                Some("ours") => {
                    git(&root, &["checkout", "--ours", "--", &relative])?;
                }
                Some("theirs") => {
                    git(&root, &["checkout", "--theirs", "--", &relative])?;
                }
                Some("content") => crate::files::FileService::new()
                    .write_file_safe(&path, data["content"].as_str().context("缺少 content")?)?,
                _ => anyhow::bail!("resolution 需要 ours/theirs/content"),
            };
            git(&root, &["add", "--", &relative])?;
        }
        _ => anyhow::bail!("未知同步操作"),
    }
    Ok(json!({"completed":true,"branch":branch,"status":git(root,&["status","--porcelain=v1"])?}))
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Temp(crate::test_support::TempWorkspace);
    impl Temp {
        fn new() -> Self {
            Self(crate::test_support::TempWorkspace::new(
                "mochi-console-transfer-",
            ))
        }
    }

    #[test]
    fn workspace_round_trip_preserves_empty_directories_and_refuses_overwrite() {
        let t = Temp::new();
        let root = t.0.join("source");
        std::fs::create_dir_all(root.join("empty")).unwrap();
        std::fs::write(root.join("note.md"), "你好\n").unwrap();
        let archive = t.0.join("out.zip");
        export_workspace(&root, &archive).unwrap();
        assert!(export_workspace(&root, &archive).is_err());
        assert!(export_workspace(&root, &root.join("recursive.zip")).is_err());
        let dest = t.0.join("imported");
        import_workspace(&archive, &dest).unwrap();
        assert_eq!(
            std::fs::read_to_string(dest.join("note.md")).unwrap(),
            "你好\n"
        );
        assert!(dest.join("empty").is_dir());
        assert!(import_workspace(&archive, &dest).is_err());
    }
    #[test]
    fn archive_rejects_traversal_aliases_and_duplicates_without_creating_destination() {
        let t = Temp::new();
        for (i, names) in [
            vec!["../escape"],
            vec!["foo:ads"],
            vec!["CON.txt"],
            vec!["a.txt", "A.txt"],
        ]
        .iter()
        .enumerate()
        {
            let archive = t.0.join(format!("{i}.zip"));
            let mut writer = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
            for name in names {
                writer
                    .start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                writer.write_all(b"content").unwrap();
            }
            writer.finish().unwrap();
            let dest = t.0.join(format!("dest{i}"));
            assert!(import_workspace(&archive, &dest).is_err());
            assert!(!dest.exists());
        }
    }
    #[test]
    fn installer_fingerprint_tracks_bytes() {
        let t = Temp::new();
        let p = t.0.join("binary");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(
            fingerprint(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
    #[test]
    fn plugin_install_validates_then_preserves_existing_installation() {
        let t = Temp::new();
        let root = t.0.join("workspace");
        let project = t.0.join("plugin");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir(&project).unwrap();
        std::fs::write(
            project.join("manifest.json"),
            r#"{"manifestVersion":2,"id":"console-test","name":"Console test","version":"1.0.0"}"#,
        )
        .unwrap();
        let archive = t.0.join("plugin.zip");
        let svc = crate::plugins::PluginService::new(&root);
        svc.package_dir(&project, &archive).unwrap();
        assert_eq!(
            install_plugin(&root, &archive).unwrap()["manifest"]["id"],
            "console-test"
        );
        let installed = svc.root().join("console-test");
        std::fs::write(installed.join("keep.txt"), "user config").unwrap();
        assert!(install_plugin(&root, &archive).is_err());
        assert!(installed.join("keep.txt").exists());
        svc.set_enabled("console-test", false).unwrap();
        assert!(!svc.list().unwrap()[0].enabled);
        svc.set_enabled("console-test", true).unwrap();
        assert!(svc.list().unwrap()[0].enabled);
    }
    #[test]
    fn plugin_install_from_directory_packages_and_installs_the_source_tree() {
        let t = Temp::new();
        let root = t.0.join("workspace");
        let project = t.0.join("reading-journal");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir(&project).unwrap();
        std::fs::write(
            project.join("manifest.json"),
            r#"{"manifestVersion":2,"id":"directory-test","name":"Directory test","version":"1.0.0","contributions":{"ui":"ui.json"}}"#,
        )
        .unwrap();
        std::fs::write(
            project.join("ui.json"),
            r#"{"kind":"workspace","title":"Reading Journal"}"#,
        )
        .unwrap();

        let installed = install_plugin(&root, &project).unwrap();
        assert_eq!(installed["manifest"]["id"], "directory-test");
        assert_eq!(
            std::fs::read_to_string(root.join(".mochi/plugins/directory-test/ui.json")).unwrap(),
            r#"{"kind":"workspace","title":"Reading Journal"}"#
        );
    }
    #[test]
    fn plugin_directory_install_reports_missing_files_and_unsupported_ui_field() {
        let t = Temp::new();
        let root = t.0.join("workspace");
        let missing_main = t.0.join("missing-main");
        let missing_ui = t.0.join("missing-ui");
        let legacy_ui = t.0.join("legacy-ui");
        let missing_icon = t.0.join("missing-icon");
        std::fs::create_dir_all(&root).unwrap();
        for directory in [&missing_main, &missing_ui, &legacy_ui, &missing_icon] {
            std::fs::create_dir(directory).unwrap();
        }
        std::fs::write(
            missing_main.join("manifest.json"),
            r#"{"manifestVersion":3,"id":"missing-main","name":"Missing main","version":"1.0.0","main":"main.js"}"#,
        )
        .unwrap();
        std::fs::write(
            missing_ui.join("manifest.json"),
            r#"{"manifestVersion":2,"id":"missing-ui","name":"Missing UI","version":"1.0.0","contributions":{"ui":"ui.json"}}"#,
        )
        .unwrap();
        std::fs::write(
            legacy_ui.join("manifest.json"),
            r#"{"manifestVersion":2,"id":"legacy-ui","name":"Legacy UI","version":"1.0.0","ui":"ui.json"}"#,
        )
        .unwrap();
        std::fs::write(
            missing_icon.join("manifest.json"),
            r#"{"manifestVersion":2,"id":"missing-icon","name":"Missing icon","version":"1.0.0","icon":"icon.svg"}"#,
        )
        .unwrap();

        let main_error = install_plugin(&root, &missing_main)
            .unwrap_err()
            .to_string();
        assert!(main_error.contains("插件入口文件不存在：main.js"));
        let ui_error = install_plugin(&root, &missing_ui).unwrap_err().to_string();
        assert!(ui_error.contains("插件 UI 文件不存在：ui.json"));
        let legacy_error = install_plugin(&root, &legacy_ui).unwrap_err().to_string();
        assert!(legacy_error.contains("顶层 ui 字段无效"));
        assert!(legacy_error.contains("contributions.ui"));
        let icon_error = install_plugin(&root, &missing_icon)
            .unwrap_err()
            .to_string();
        assert!(icon_error.contains("插件图标文件不存在：icon.svg"));
        assert!(crate::plugins::PluginService::new(&root)
            .list()
            .unwrap()
            .is_empty());
    }
    #[test]
    fn plugin_directory_install_refuses_duplicates_without_replacing_existing_files() {
        let t = Temp::new();
        let root = t.0.join("workspace");
        let project = t.0.join("plugin");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir(&project).unwrap();
        std::fs::write(
            project.join("manifest.json"),
            r#"{"manifestVersion":2,"id":"directory-duplicate","name":"Directory duplicate","version":"1.0.0"}"#,
        )
        .unwrap();
        let svc = crate::plugins::PluginService::new(&root);
        install_plugin(&root, &project).unwrap();
        let installed = svc.root().join("directory-duplicate");
        std::fs::write(installed.join("keep.txt"), "user config").unwrap();

        assert!(install_plugin(&root, &project).is_err());
        assert_eq!(
            std::fs::read_to_string(installed.join("keep.txt")).unwrap(),
            "user config"
        );

        std::fs::write(installed.join("manifest.json"), "damaged").unwrap();
        assert!(install_plugin(&root, &project).is_err());
        assert_eq!(
            std::fs::read_to_string(installed.join("manifest.json")).unwrap(),
            "damaged"
        );
        assert_eq!(
            std::fs::read_to_string(installed.join("keep.txt")).unwrap(),
            "user config"
        );
    }
    #[test]
    fn sync_reads_real_git_worktree_and_rejects_unknown_remote() {
        let t = Temp::new();
        let svc = crate::git::GitService::new(&t.0);
        svc.ensure_repository().unwrap();
        std::fs::write(t.0.join("note.md"), "uncommitted").unwrap();
        let state = sync(&t.0, "status", &json!({})).unwrap();
        assert!(state["status"].as_str().unwrap().contains("note.md"));
        assert!(sync(&t.0, "push", &json!({"remote":"missing-remote"}))
            .unwrap_err()
            .to_string()
            .contains("remote"));
    }
}

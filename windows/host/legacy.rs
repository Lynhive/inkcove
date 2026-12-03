//! 兼容旧版外部插件宿主启动入口；原生主进程本身不加载 WebView。
use std::{
    path::{Path, PathBuf},
    process::Command,
};
pub fn repository() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .ancestors()
        .find(|p| p.join("package.json").is_file() && p.join("electron").is_dir())
        .map(Path::to_path_buf)
}
pub fn extensions(executable: Option<&Path>) -> Option<PathBuf> {
    executable
        .and_then(Path::parent)
        .map(|p| p.join("extensions"))
        .or_else(|| repository().map(|r| r.join("extensions")))
}
pub fn launch(executable: Option<&Path>, workspace: Option<&Path>) -> anyhow::Result<()> {
    let mut command = if let Some(exe) = executable {
        Command::new(exe)
    } else {
        let root = repository()
            .ok_or_else(|| anyhow::anyhow!(mochi_i18n::text("runtime.legacy.select")))?;
        let exe = root.join("node_modules/electron/dist/electron.exe");
        if !exe.is_file()
            || !root.join("dist-electron/main.js").is_file()
            || !root.join("dist/index.html").is_file()
        {
            anyhow::bail!(mochi_i18n::text("runtime.legacy.not_built"))
        }
        let mut cmd = Command::new(exe);
        cmd.arg(&root).current_dir(root);
        cmd
    };
    command.env_remove("ELECTRON_RUN_AS_NODE");
    if let Some(path) = workspace {
        command.arg(format!("--mochi-workspace={}", path.display()));
    }
    command.arg("--mochi-open-plugins");
    #[cfg(windows)]
    {
        use mochi_platform::process::HiddenCommandExt;
        command.hide_window();
    }
    command.spawn()?;
    Ok(())
}

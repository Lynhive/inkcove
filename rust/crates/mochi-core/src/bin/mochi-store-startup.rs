//! 稳定的 MSIX 自启动入口，附带显式的后台启动参数转发。
#![cfg_attr(windows, windows_subsystem = "windows")]
fn main() -> std::io::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("inkcove-store-startup {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let executable = std::env::current_exe()?;
    let app = executable
        .parent()
        .ok_or_else(|| std::io::Error::other("Missing package directory"))?
        .join("Inkcove.exe");
    let mut command = std::process::Command::new(app);
    command.arg("--autostart");
    #[cfg(windows)]
    {
        use mochi_platform::process::HiddenCommandExt;
        command.hide_window();
    }
    command.spawn()?;
    Ok(())
}

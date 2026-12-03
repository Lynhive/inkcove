//! IExpress 只能稳定启动解包后的 `.exe`，不能可靠执行 `.cmd` 或带参数的命令。
//! 此启动器位于同一个解包目录，负责隐藏地执行 `install.ps1` 并将退出码返给 IExpress。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use mochi_platform::process::hidden_command;

fn system_powershell_path() -> std::path::PathBuf {
    let system_root = std::env::var_os("SystemRoot")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    system_root
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

fn main() {
    let result = (|| -> Result<(), String> {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let root = executable
            .parent()
            .ok_or_else(|| "Invalid installer bootstrapper path".to_owned())?;
        let script = root.join("install.ps1");
        if !script.is_file() {
            return Err("Installer script install.ps1 not found".into());
        }
        let powershell = system_powershell_path();
        let status = hidden_command(&powershell)
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(script)
            .status()
            .map_err(|error| format!("Failed to launch installer script: {error}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "Installer script exited with code {}",
                status.code().unwrap_or(-1)
            ))
        }
    })();
    if result.is_err() {
        std::process::exit(1);
    }
}

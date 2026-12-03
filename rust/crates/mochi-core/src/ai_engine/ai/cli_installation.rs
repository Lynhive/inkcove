//! 供 AI 设置界面使用的原生提供商 CLI 只读探测。
//!
//! 本模块不启动 CLI 进程、不读取凭据或配置文件，也不发起网络请求。
//! 运行时进程启动器复用同一路径解析逻辑，确保界面显示为已安装的路径即为实际执行路径。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

pub const CODEX_SUBSCRIPTION: &str = "codex-subscription";
pub const CLAUDE_CODE: &str = "claude-code";
pub const GROK_CLI: &str = "grok-cli";

/// Detect an installed native CLI using the saved executable setting, PATH,
/// and documented per-user install locations. A missing explicit path does
/// not silently select a different installation.
pub fn detect(protocol: &str, configured_executable: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    let path_directories = env::split_paths(&path).collect::<Vec<_>>();
    let home = user_home_directory();
    let app_data = env::var_os("APPDATA").map(PathBuf::from);
    resolve_with_locations(
        protocol,
        configured_executable,
        &path_directories,
        home.as_deref(),
        app_data.as_deref(),
    )
}

/// Shared runtime resolver. Provider process modules map `None` to their own
/// stable error code/message, while `detect` exposes the same result to UI.
pub(crate) fn resolve(protocol: &str, configured_executable: &str) -> Option<PathBuf> {
    detect(protocol, configured_executable)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Provider {
    Codex,
    Claude,
    Grok,
}

impl Provider {
    fn parse(protocol: &str) -> Option<Self> {
        match protocol {
            CODEX_SUBSCRIPTION => Some(Self::Codex),
            CLAUDE_CODE => Some(Self::Claude),
            GROK_CLI => Some(Self::Grok),
            _ => None,
        }
    }

    fn command_name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Grok => "grok",
        }
    }
}

fn resolve_with_locations(
    protocol: &str,
    configured_executable: &str,
    path_directories: &[PathBuf],
    home: Option<&Path>,
    app_data: Option<&Path>,
) -> Option<PathBuf> {
    #[cfg(not(windows))]
    let _ = app_data;
    let provider = Provider::parse(protocol)?;
    let configured = configured_executable.trim().trim_matches('"');
    let command = if configured.is_empty() {
        provider.command_name()
    } else {
        configured
    };
    let input = PathBuf::from(command);

    // A path with directory components is an explicit choice. Do not fall
    // through to PATH or a second install if it is stale or invalid. Codex's
    // npm .cmd/.ps1 launchers are the exception: resolve their bundled native
    // executable rather than trying to start a Windows script via CreateProcess.
    if is_explicit_path(command, &input) {
        return existing_native_executable(&input).or_else(|| {
            #[cfg(windows)]
            if provider == Provider::Codex && is_codex_launcher(&input) {
                return input.parent().and_then(npm_native_executable);
            }
            None
        });
    }

    for directory in path_directories {
        if let Some(executable) = existing_native_executable(&directory.join(command)) {
            return Some(executable);
        }
        #[cfg(windows)]
        if provider == Provider::Codex && is_codex_launcher(&input) {
            if let Some(executable) = npm_native_executable(directory) {
                return Some(executable);
            }
        }
    }

    // Only the canonical command name may use standard install locations.
    // An arbitrary configured bare command that is missing remains missing.
    if !is_canonical_command(provider, command) {
        return None;
    }

    match provider {
        Provider::Claude => home
            .map(|home| standard_user_bin(home, "claude"))
            .and_then(|candidate| existing_native_executable(&candidate)),
        Provider::Grok => home
            .map(|home| standard_user_bin(home, "grok"))
            .and_then(|candidate| existing_native_executable(&candidate)),
        Provider::Codex => {
            #[cfg(windows)]
            if let Some(app_data) = app_data {
                if let Some(executable) = npm_native_executable(&app_data.join("npm")) {
                    return Some(executable);
                }
            }
            None
        }
    }
}

fn is_explicit_path(raw: &str, path: &Path) -> bool {
    path.is_absolute() || path.components().count() > 1 || raw.contains('/') || raw.contains('\\')
}

fn is_canonical_command(provider: Provider, name: &str) -> bool {
    let lowercase = name.to_ascii_lowercase();
    let stem = lowercase
        .strip_suffix(".exe")
        .or_else(|| lowercase.strip_suffix(".cmd"))
        .or_else(|| lowercase.strip_suffix(".ps1"))
        .unwrap_or(&lowercase);
    stem == provider.command_name()
}

fn standard_user_bin(home: &Path, command: &str) -> PathBuf {
    let filename = if cfg!(windows) {
        format!("{command}.exe")
    } else {
        command.to_owned()
    };
    match command {
        "claude" => home.join(".local").join("bin").join(filename),
        "grok" => home.join(".grok").join("bin").join(filename),
        _ => home.join(filename),
    }
}

pub(crate) fn user_home_directory() -> Option<PathBuf> {
    #[cfg(windows)]
    let home = env::var_os("USERPROFILE").map(PathBuf::from);
    #[cfg(not(windows))]
    let home = env::var_os("HOME").map(PathBuf::from);
    home.filter(|path| path.is_absolute())
}

fn existing_native_executable(path: &Path) -> Option<PathBuf> {
    let candidates = if path.extension().is_none() {
        #[cfg(windows)]
        {
            vec![path.with_extension("exe")]
        }
        #[cfg(not(windows))]
        {
            vec![path.to_path_buf()]
        }
    } else {
        #[cfg(windows)]
        {
            if path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
            {
                vec![path.to_path_buf()]
            } else {
                Vec::new()
            }
        }
        #[cfg(not(windows))]
        {
            vec![path.to_path_buf()]
        }
    };
    candidates.into_iter().find_map(|candidate| {
        let metadata = fs::metadata(&candidate).ok()?;
        if !metadata.is_file() || !is_executable_file(&metadata) {
            return None;
        }
        fs::canonicalize(&candidate).ok()
    })
}

#[cfg(windows)]
fn is_executable_file(_metadata: &fs::Metadata) -> bool {
    true
}

#[cfg(unix)]
fn is_executable_file(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(any(windows, unix)))]
fn is_executable_file(_metadata: &fs::Metadata) -> bool {
    true
}

#[cfg(windows)]
fn is_codex_launcher(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            ["codex", "codex.exe", "codex.cmd", "codex.ps1"]
                .iter()
                .any(|expected| name.eq_ignore_ascii_case(expected))
        })
}

#[cfg(windows)]
fn npm_native_executable(directory: &Path) -> Option<PathBuf> {
    let (package, target) = if env::consts::ARCH == "aarch64" {
        ("codex-win32-arm64", "aarch64-pc-windows-msvc")
    } else {
        ("codex-win32-x64", "x86_64-pc-windows-msvc")
    };
    let package_root = directory.join("node_modules/@openai/codex");
    existing_native_executable(&package_root.join(format!(
        "node_modules/@openai/{package}/vendor/{target}/bin/codex.exe"
    )))
    .or_else(|| {
        existing_native_executable(&package_root.join(format!("vendor/{target}/bin/codex.exe")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        root: crate::test_support::TempWorkspace,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                root: crate::test_support::TempWorkspace::new("cli-installation-"),
            }
        }

        fn directory(&self, relative: &str) -> PathBuf {
            let path = self.root.join(relative);
            fs::create_dir_all(&path).unwrap();
            path
        }

        fn executable(&self, relative: &str) -> PathBuf {
            let relative_path = Path::new(relative);
            let parent = relative_path.parent().unwrap_or_else(|| Path::new(""));
            let directory = self.directory(&parent.to_string_lossy());
            let path = directory.join(relative_path.file_name().unwrap());
            fs::write(&path, b"fixture executable").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut permissions = fs::metadata(&path).unwrap().permissions();
                permissions.set_mode(0o700);
                fs::set_permissions(&path, permissions).unwrap();
            }
            path
        }
    }

    fn fixture_filename(command: &str) -> String {
        if cfg!(windows) {
            format!("{command}.exe")
        } else {
            command.to_owned()
        }
    }

    #[test]
    fn detects_standard_per_user_claude_and_grok_installs() {
        let fixture = Fixture::new();
        let claude_relative = format!("home/.local/bin/{}", fixture_filename("claude"));
        let grok_relative = format!("home/.grok/bin/{}", fixture_filename("grok"));
        let claude = fixture.executable(&claude_relative);
        let grok = fixture.executable(&grok_relative);
        let home = fixture.root.join("home");

        assert_eq!(
            resolve_with_locations(CLAUDE_CODE, "", &[], Some(&home), None),
            fs::canonicalize(claude).ok()
        );
        assert_eq!(
            resolve_with_locations(GROK_CLI, "grok", &[], Some(&home), None),
            fs::canonicalize(grok).ok()
        );
        assert!(resolve_with_locations("unknown", "", &[], Some(&home), None).is_none());
    }

    #[test]
    fn stale_explicit_path_does_not_fall_back_to_standard_install() {
        let fixture = Fixture::new();
        let home = fixture.root.join("home");
        let _installed =
            fixture.executable(&format!("home/.local/bin/{}", fixture_filename("claude")));
        let stale = fixture
            .root
            .join("explicit")
            .join(fixture_filename("claude"));
        assert!(resolve_with_locations(
            CLAUDE_CODE,
            &stale.to_string_lossy(),
            &[],
            Some(&home),
            None
        )
        .is_none());
        assert!(
            resolve_with_locations(CLAUDE_CODE, "my-claude-wrapper", &[], Some(&home), None)
                .is_none()
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_executable_resolution_rejects_shell_launchers() {
        for launcher in ["codex.cmd", "codex.ps1", "claude.cmd", "grok.cmd"] {
            assert!(existing_native_executable(Path::new(launcher)).is_none());
        }
    }

    #[cfg(windows)]
    #[test]
    fn discovers_codex_npm_native_shim_and_uses_same_path_for_explicit_launcher() {
        let fixture = Fixture::new();
        let (package, target) = if env::consts::ARCH == "aarch64" {
            ("codex-win32-arm64", "aarch64-pc-windows-msvc")
        } else {
            ("codex-win32-x64", "x86_64-pc-windows-msvc")
        };
        let relative = format!(
            "npm/node_modules/@openai/codex/node_modules/@openai/{package}/vendor/{target}/bin/codex.exe"
        );
        let native = fixture.executable(&relative);
        let npm = fixture.root.join("npm");
        let path = [npm.clone()];
        assert_eq!(
            resolve_with_locations(CODEX_SUBSCRIPTION, "codex", &path, None, None),
            fs::canonicalize(&native).ok()
        );
        let launcher = npm.join("codex.cmd");
        fs::write(&launcher, b"@echo off").unwrap();
        assert_eq!(
            resolve_with_locations(
                CODEX_SUBSCRIPTION,
                &launcher.to_string_lossy(),
                &[],
                None,
                None
            ),
            fs::canonicalize(native).ok()
        );
    }
}

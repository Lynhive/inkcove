use super::{Language, MEMORY_LIMIT_MIB, PYTHON_VERSION};
use serde_json::Value;
use std::{
    collections::HashSet,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug)]
pub(super) struct RuntimeInfo {
    pub executable: PathBuf,
    pub version: Option<String>,
    pub bundled: bool,
    pub source: &'static str,
}

pub(super) fn resolve(
    language: Language,
    app_dir: &Path,
    path: Option<&OsStr>,
) -> Result<RuntimeInfo, String> {
    if language == Language::Python {
        return resolve_python(app_dir, path, probe_python);
    }
    if !cfg!(windows) {
        return Err("此脚本语言仅在 Windows 上可用".into());
    }
    let system =
        PathBuf::from(std::env::var_os("SystemRoot").ok_or("SystemRoot 不可用")?).join("System32");
    let executable = system.join(if language == Language::Cmd {
        "cmd.exe"
    } else {
        "WindowsPowerShell/v1.0/powershell.exe"
    });
    if !executable.is_file() {
        return Err(format!("{} 运行环境不可用", language.name()));
    }
    Ok(RuntimeInfo {
        executable,
        version: None,
        bundled: false,
        source: "system",
    })
}

fn bundled_python(app_dir: &Path) -> Option<PathBuf> {
    let dir = app_dir.join("runtime/python");
    for name in [
        "python.exe",
        "python314.zip",
        "python314.dll",
        "python314._pth",
        "LICENSE.txt",
    ] {
        if !dir.join(name).is_file() {
            return None;
        }
    }
    let manifest_path = if dir.join("inkcove-runtime.json").is_file() {
        dir.join("inkcove-runtime.json")
    } else {
        dir.join("mochi-runtime.json")
    };
    let manifest: Value = serde_json::from_slice(&fs::read(manifest_path).ok()?).ok()?;
    (manifest["version"].as_str() == Some(PYTHON_VERSION)).then(|| dir.join("python.exe"))
}

fn python_candidates(path: Option<&OsStr>) -> Vec<PathBuf> {
    let directories: Vec<_> = path
        .map(std::env::split_paths)
        .into_iter()
        .flatten()
        .filter(|path| path.is_absolute())
        .collect();
    let names = if cfg!(windows) {
        ["python.exe", "python3.exe"]
    } else {
        ["python", "python3"]
    };
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for name in names {
        for directory in &directories {
            let candidate = directory.join(name);
            // Windows Store 的未安装别名可能是零字节占位符，不能当作解释器。
            if !fs::metadata(&candidate).is_ok_and(|meta| meta.is_file() && meta.len() > 0) {
                continue;
            }
            // 保留 PATH 中的入口：虚拟环境的 python 可能是符号链接，
            // 改成链接目标会让解释器丢失该环境的 pyvenv.cfg。
            if seen.insert(candidate.clone()) {
                candidates.push(candidate);
            }
        }
    }
    candidates
}

fn resolve_python(
    app_dir: &Path,
    path: Option<&OsStr>,
    mut probe: impl FnMut(&Path) -> Option<String>,
) -> Result<RuntimeInfo, String> {
    if let Some(executable) = bundled_python(app_dir) {
        if let Some(version) = probe(&executable).filter(|version| version == PYTHON_VERSION) {
            return Ok(RuntimeInfo {
                executable,
                version: Some(version),
                bundled: true,
                source: "bundled",
            });
        }
    }
    for executable in python_candidates(path) {
        if let Some(version) = probe(&executable) {
            return Ok(RuntimeInfo {
                executable,
                version: Some(version),
                bundled: false,
                source: "path",
            });
        }
    }
    Err("未找到可启动的随包 Python 或系统 python/python3".into())
}

fn probe_python(executable: &Path) -> Option<String> {
    let mut command = Command::new(executable);
    command.args(["-I", "-X", "utf8", "-c", "import json,sys; print(json.dumps({'major':sys.version_info[0],'version':'.'.join(map(str,sys.version_info[:3]))}))"]);
    if let Some(parent) = executable.parent() {
        command.current_dir(parent);
    }
    // 复用有界输出、无窗口、超时及进程树回收；探测只执行固定版本查询。
    let result = crate::shell::run_process(
        &mut command,
        Some(2000),
        None,
        Some(MEMORY_LIMIT_MIB * 1024 * 1024),
    );
    if !result.ok || result.stdout.len() > 4096 {
        return None;
    }
    parse_python_version(&result.stdout)
}

fn parse_python_version(output: &str) -> Option<String> {
    let value: Value = serde_json::from_str(output.trim()).ok()?;
    if value["major"].as_u64() != Some(3) {
        return None;
    }
    let version = value["version"].as_str()?;
    let parts = version.split('.').collect::<Vec<_>>();
    (parts.len() == 3
        && parts[0] == "3"
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())))
    .then(|| version.to_owned())
}

pub(super) fn recommended_language(available: &[(Language, bool)]) -> Option<Language> {
    [Language::Python, Language::Powershell, Language::Cmd]
        .into_iter()
        .find(|language| {
            available
                .iter()
                .any(|(candidate, ready)| candidate == language && *ready)
        })
}

pub(super) fn python_unavailable_message(error: &str, recommended: Option<&str>) -> String {
    match recommended {
        Some(language @ ("powershell" | "cmd")) => format!("{error}；请将脚本源码改写为 {language} 并设置 language={language}，不要重复提交 Python 源码"),
        _ => format!("{error}；请用 script_environment 查看可用环境，并将脚本源码改写为可用的 PowerShell 或 CMD，不能把 Python 源码交给其他解释器"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::tests::Fixture;

    fn fake_python(directory: &Path, name: &str) -> PathBuf {
        fs::create_dir_all(directory).unwrap();
        let path = directory.join(if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.into()
        });
        fs::write(&path, "probe fixture; never executed").unwrap();
        path.canonicalize().unwrap()
    }

    #[test]
    fn failed_python_continues_to_python3_and_reports_its_actual_version() {
        let fixture = Fixture::new();
        let python = fake_python(&fixture.0.join("bin"), "python");
        let python3 = fake_python(&fixture.0.join("bin"), "python3");
        let path = std::env::join_paths([python.parent().unwrap()]).unwrap();
        let mut attempted = Vec::new();
        let info = resolve_python(&fixture.0, Some(&path), |candidate| {
            attempted.push(candidate.to_owned());
            (candidate == python3).then(|| "3.10.0".into())
        })
        .unwrap();
        assert_eq!(attempted, [python, python3.clone()]);
        assert_eq!(info.executable, python3);
        assert_eq!(info.version.as_deref(), Some("3.10.0"));
        assert!(!info.bundled);
        assert_eq!(info.source, "path");
    }

    #[test]
    fn healthy_bundle_wins_and_broken_bundle_falls_back_to_path() {
        let fixture = Fixture::new();
        let dir = fixture.0.join("runtime/python");
        fs::create_dir_all(&dir).unwrap();
        for name in [
            "python.exe",
            "python314.zip",
            "python314.dll",
            "python314._pth",
            "LICENSE.txt",
        ] {
            fs::write(dir.join(name), "fixture").unwrap();
        }
        fs::write(
            dir.join("mochi-runtime.json"),
            serde_json::json!({"version":PYTHON_VERSION}).to_string(),
        )
        .unwrap();
        let system = fake_python(&fixture.0.join("bin"), "python");
        let path = std::env::join_paths([system.parent().unwrap()]).unwrap();
        let bundle = dir.join("python.exe");
        let info = resolve_python(&fixture.0, Some(&path), |candidate| {
            assert_eq!(candidate, bundle);
            Some(PYTHON_VERSION.into())
        })
        .unwrap();
        assert!(info.bundled);
        assert_eq!(info.source, "bundled");
        let info = resolve_python(&fixture.0, Some(&path), |candidate| {
            (candidate == system).then(|| "3.11.9".into())
        })
        .unwrap();
        assert_eq!(info.executable, system);
        assert!(!info.bundled);
    }

    #[test]
    fn empty_relative_and_zero_byte_candidates_are_not_executed() {
        let fixture = Fixture::new();
        let path =
            std::env::join_paths([Path::new(""), Path::new("relative"), fixture.0.as_path()])
                .unwrap();
        let candidate = fixture.0.join(if cfg!(windows) {
            "python.exe"
        } else {
            "python"
        });
        fs::write(candidate, "").unwrap();
        assert!(python_candidates(Some(&path)).is_empty());
        assert!(resolve_python(&fixture.0, None, |_| panic!("no interpreter should run")).is_err());
    }

    #[test]
    fn no_python_selects_powershell_then_cmd_and_requires_rewriting_source() {
        assert_eq!(
            recommended_language(&[(Language::Cmd, true), (Language::Powershell, true)]),
            Some(Language::Powershell)
        );
        assert_eq!(
            recommended_language(&[
                (Language::Python, false),
                (Language::Powershell, false),
                (Language::Cmd, true)
            ]),
            Some(Language::Cmd)
        );
        assert_eq!(recommended_language(&[]), None);
        assert_eq!(
            recommended_language(&[(Language::Python, true), (Language::Cmd, true)]),
            Some(Language::Python)
        );
        let message = python_unavailable_message("missing", Some("powershell"));
        assert!(message.contains("改写"));
        assert!(message.contains("language=powershell"));
    }

    #[test]
    fn probe_rejects_python2_and_non_interpreter_output() {
        assert_eq!(
            parse_python_version(r#"{"major":3,"version":"3.10.0"}"#).as_deref(),
            Some("3.10.0")
        );
        assert!(parse_python_version(r#"{"major":2,"version":"2.7.18"}"#).is_none());
        assert!(parse_python_version("Open Microsoft Store").is_none());
        assert!(parse_python_version(r#"{"major":3,"version":"not-a-version"}"#).is_none());
    }
}

//! 独立窗口共享工作区文件，通过既有保存版本检查避免覆盖另一窗口的编辑。
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Launch {
    pub secondary: bool,
    pub autostart: bool,
    pub workspace: Option<PathBuf>,
    pub document: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    pub ai: bool,
    pub window_pos: Option<(i32, i32)>,
}
impl Launch {
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Self {
        Self::parse_with_cwd(args, None)
    }

    pub fn parse_with_cwd(args: impl IntoIterator<Item = OsString>, cwd: Option<&Path>) -> Self {
        let mut out = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == "--new-window" {
                out.secondary = true;
            } else if arg == "--autostart" {
                out.autostart = true;
            } else if arg == "--workspace" {
                out.workspace = args.next().map(PathBuf::from);
            } else if arg == "--open" {
                out.document = args.next().map(PathBuf::from);
            } else if arg == "--window-pos" {
                if let Some(raw) = args.next() {
                    let text = raw.to_string_lossy();
                    if let Some((lx, ly)) = text.trim().split_once(',') {
                        if let (Ok(x), Ok(y)) = (lx.trim().parse::<i32>(), ly.trim().parse::<i32>())
                        {
                            out.window_pos = Some((x, y));
                        }
                    }
                }
            } else if arg == "--ai" {
                out.ai = true;
            } else {
                let text = arg.to_string_lossy();
                let trimmed = text.trim().trim_matches('"');
                if trimmed.is_empty()
                    || trimmed.starts_with('-')
                    || mochi_core::mochi_url::strip_app_scheme(trimmed).is_some()
                {
                    continue;
                }
                let raw_path = PathBuf::from(trimmed);
                let resolved = match cwd.filter(|_| raw_path.is_relative()) {
                    Some(base) => base.join(&raw_path),
                    None => raw_path,
                };
                out.files.push(resolved);
            }
        }
        out
    }

    pub fn defer_workspace(&self) -> bool {
        self.autostart
            && !self.secondary
            && self.document.is_none()
            && self.files.is_empty()
            && !self.ai
    }
    fn arguments(
        workspace: Option<&Path>,
        document: Option<&Path>,
        ai: bool,
        window_pos: Option<(i32, i32)>,
    ) -> Vec<OsString> {
        let mut args = vec![OsString::from("--new-window")];
        if let Some(path) = workspace {
            args.extend(["--workspace".into(), path.as_os_str().to_owned()]);
        }
        if let Some(path) = document {
            args.extend(["--open".into(), path.as_os_str().to_owned()]);
        }
        if ai {
            args.push("--ai".into());
        }
        if let Some((x, y)) = window_pos {
            args.extend(["--window-pos".into(), format!("{x},{y}").into()]);
        }
        args
    }
}
pub fn current() -> &'static Launch {
    static LAUNCH: std::sync::OnceLock<Launch> = std::sync::OnceLock::new();
    LAUNCH.get_or_init(|| {
        let cwd = std::env::current_dir().ok();
        Launch::parse_with_cwd(std::env::args_os().skip(1), cwd.as_deref())
    })
}
pub fn spawn(workspace: Option<&Path>, document: Option<&Path>, ai: bool) -> std::io::Result<()> {
    spawn_at(workspace, document, ai, None)
}
pub fn spawn_at(
    workspace: Option<&Path>,
    document: Option<&Path>,
    ai: bool,
    window_pos: Option<(i32, i32)>,
) -> std::io::Result<()> {
    use mochi_platform::process::hidden_command;
    hidden_command(std::env::current_exe()?)
        .args(Launch::arguments(workspace, document, ai, window_pos))
        .spawn()?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_window_arguments_preserve_unicode_and_spaces_without_shell() {
        let root = Path::new("D:\\知识库\\项目 空间");
        let file = root.join("产品规划 1.mcb");
        let parsed = Launch::parse(Launch::arguments(
            Some(root),
            Some(&file),
            true,
            Some((180, 96)),
        ));
        assert_eq!(
            parsed,
            Launch {
                secondary: true,
                autostart: false,
                workspace: Some(root.into()),
                document: Some(file),
                files: Vec::new(),
                ai: true,
                window_pos: Some((180, 96)),
            }
        );
        assert!(Launch::parse(["--autostart".into()]).defer_workspace());
        assert!(!Launch::parse(["--autostart".into(), "--ai".into()]).defer_workspace());
    }

    #[test]
    fn positional_file_arguments_resolve_against_cwd_and_disable_deferred_autostart() {
        let cwd = if cfg!(windows) {
            PathBuf::from(r"D:\桌面\测试目录")
        } else {
            PathBuf::from("/桌面/测试目录")
        };
        let absolute = if cfg!(windows) {
            PathBuf::from(r"C:\任意路径\二进制 文件.bin")
        } else {
            PathBuf::from("/任意路径/二进制 文件.bin")
        };
        let parsed = Launch::parse_with_cwd(
            [
                "相对笔记.txt".into(),
                absolute.to_string_lossy().into_owned().into(),
                "inkcove://agenda".into(),
                "--unknown-flag".into(),
            ],
            Some(&cwd),
        );
        assert_eq!(
            parsed.files,
            vec![cwd.join("相对笔记.txt"), absolute]
        );
        assert!(
            !Launch::parse(["--autostart".into(), cwd.join("a.txt").into_os_string()])
                .defer_workspace(),
            "startup with explicit file argument must not stay hidden in deferred autostart"
        );
    }
}

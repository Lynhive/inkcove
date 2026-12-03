//! 文档脚本的本机安全设置。信任使用规范化后的真实路径，不能由文档内容声明。
use crate::{paths, settings::SettingsService};
use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag};
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    path::{Path, PathBuf},
};

pub const LEVEL_KEY: &str = "security.documentScripts";
pub const TRUSTED_TARGETS_KEY: &str = "security.scriptTrustedTargets";
pub const MARKERS_KEY: &str = "security.scriptMarkers";
pub const STATUS_KEY: &str = "security.scriptStatusHint";
/// 文件树后台标记的单文件读取预算；实际执行权限不依赖扫描结果。
pub const FILE_SCAN_LIMIT_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    #[default]
    Disabled,
    TrustedOnly,
    Enabled,
}

impl Level {
    pub fn from_setting(value: &str) -> Self {
        match value {
            "trusted-only" => Self::TrustedOnly,
            "enabled" => Self::Enabled,
            _ => Self::Disabled,
        }
    }

    pub fn allows(self, trusted: bool) -> bool {
        match self {
            Self::Disabled => false,
            Self::TrustedOnly => trusted,
            Self::Enabled => true,
        }
    }
}

pub fn level(settings: &SettingsService) -> Level {
    Level::from_setting(
        &settings
            .get(&format!("app.{LEVEL_KEY}"))
            .unwrap_or_default(),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    File,
    Folder,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedTarget {
    pub path: PathBuf,
    pub kind: TargetKind,
}

pub fn parse_targets(raw: &str) -> Vec<TrustedTarget> {
    serde_json::from_str::<Vec<TrustedTarget>>(raw)
        .unwrap_or_default()
        .into_iter()
        .filter(|target| target.path.is_absolute())
        .collect()
}

pub fn trusted_targets(settings: &SettingsService) -> Vec<TrustedTarget> {
    parse_targets(
        &settings
            .get(&format!("app.{TRUSTED_TARGETS_KEY}"))
            .unwrap_or_default(),
    )
}

fn targets_allow(targets: &[TrustedTarget], path: &Path) -> bool {
    targets.iter().any(|target| match target.kind {
        TargetKind::File => paths::paths_equal(&target.path, path),
        TargetKind::Folder => paths::path_is_within(&target.path, path),
    })
}

pub fn is_trusted(settings: &SettingsService, path: &Path) -> bool {
    let Ok(path) = path.canonicalize() else {
        return false;
    };
    targets_allow(&trusted_targets(settings), &path)
}

/// 菜单撤销仅针对显式条目；父文件夹授予的信任应在设置中撤销父目标。
pub fn is_explicitly_trusted(settings: &SettingsService, path: &Path) -> bool {
    let canonical = path.canonicalize().ok();
    trusted_targets(settings).iter().any(|target| {
        paths::paths_equal(&target.path, path)
            || canonical
                .as_ref()
                .is_some_and(|path| paths::paths_equal(&target.path, path))
    })
}

pub fn ensure_allowed(settings: &SettingsService, path: Option<&Path>) -> Result<(), String> {
    let mode = level(settings);
    if mode
        .allows(mode == Level::TrustedOnly && path.is_some_and(|path| is_trusted(settings, path)))
    {
        return Ok(());
    }
    match mode {
        Level::Enabled => Ok(()),
        Level::TrustedOnly => Err(mochi_i18n::pick(
            "此文档尚未受信任。请在脚本安全设置中查看信任对象，或右键信任自己的文件 / 文件夹。",
            "This document is not trusted yet. Review trusted targets in Script Security settings, or right-click to trust your file or folder.",
        )
        .into()),
        Level::Disabled => Err(mochi_i18n::pick(
            "文档脚本已完全禁用。请先打开自定义设置中的“脚本安全”，选择仅启用已信任目标或启用。",
            "Document scripts are disabled. Open Script Security in Settings and choose Trusted Targets Only or Enabled.",
        )
        .into()),
    }
}

/// 关闭全局保护后，信任列表仍保留；完全禁用时任何信任都不授予执行权。
pub fn set_trusted(settings: &SettingsService, path: &Path, trusted: bool) -> anyhow::Result<()> {
    let mut targets = trusted_targets(settings);
    if trusted {
        anyhow::ensure!(
            level(settings) == Level::TrustedOnly,
            "{}",
            mochi_i18n::pick(
                "只有“仅启用已信任目标”模式可添加信任对象",
                "Trusted targets can only be added in Trusted Targets Only mode",
            )
        );
        let path = path.canonicalize()?;
        let kind = if path.is_dir() {
            TargetKind::Folder
        } else {
            anyhow::ensure!(
                path.is_file(),
                "{}",
                mochi_i18n::pick(
                    "信任对象必须是文件或文件夹",
                    "A trusted target must be a file or folder",
                )
            );
            TargetKind::File
        };
        if !targets
            .iter()
            .any(|target| target.kind == kind && paths::paths_equal(&target.path, &path))
        {
            targets.push(TrustedTarget { path, kind });
        }
    } else {
        // 管理列表时，已删除的目标也应可以撤销。
        let canonical = path.canonicalize().ok();
        targets.retain(|target| {
            !paths::paths_equal(&target.path, path)
                && !canonical
                    .as_ref()
                    .is_some_and(|path| paths::paths_equal(&target.path, path))
        });
    }
    settings.set(
        &format!("app.{TRUSTED_TARGETS_KEY}"),
        &serde_json::to_string(&targets)?,
    );
    settings.flush()
}

/// 解析代码块而非字符串匹配，避免普通文本和外层示例代码被误标为可运行脚本。
pub fn contains_script(markdown: &str) -> bool {
    Parser::new(markdown).any(|event| {
        matches!(event,
        Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info)))
            if info.split_whitespace().next() == Some("mochi-button"))
    })
}

pub fn file_contains_script(path: &Path) -> bool {
    if !path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("md")
            || extension.eq_ignore_ascii_case("mc")
            || extension.eq_ignore_ascii_case("markdown")
    }) {
        return false;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(metadata) = file.metadata() else {
        return false;
    };
    if !metadata.is_file() || metadata.len() > FILE_SCAN_LIMIT_BYTES {
        return false;
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    if file
        .take(FILE_SCAN_LIMIT_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > FILE_SCAN_LIMIT_BYTES
        || bytes.contains(&0)
    {
        return false;
    }
    String::from_utf8(bytes).is_ok_and(|text| contains_script(&text))
}

/// 映射目录导入时在后台寻找一个提示样例，不跟随子项链接，也不加载脚本。
pub fn first_script_document(path: &Path) -> Option<PathBuf> {
    let mut pending = vec![path.to_path_buf()];
    while let Some(path) = pending.pop() {
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_file() {
            if file_contains_script(&path) {
                return Some(path);
            }
        } else if metadata.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&path) {
                pending.extend(entries.filter_map(Result::ok).map(|entry| entry.path()));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_and_missing_modes_fail_closed() {
        assert_eq!(Level::from_setting(""), Level::Disabled);
        assert_eq!(Level::from_setting("true"), Level::Disabled);
        assert_eq!(Level::from_setting("trusted-only"), Level::TrustedOnly);
        assert_eq!(Level::from_setting("enabled"), Level::Enabled);
        let descriptor = crate::app_settings::descriptor(LEVEL_KEY).unwrap();
        assert_eq!(
            descriptor.default_value,
            crate::app_settings::SettingValue::Text("disabled".into())
        );
    }

    #[test]
    fn complete_execution_policy_matrix() {
        assert!(!Level::Disabled.allows(false));
        assert!(!Level::Disabled.allows(true));
        assert!(!Level::TrustedOnly.allows(false));
        assert!(Level::TrustedOnly.allows(true));
        assert!(Level::Enabled.allows(false));
        assert!(Level::Enabled.allows(true));
    }

    #[test]
    fn file_and_folder_trust_respect_component_boundaries() {
        let folder = std::env::current_dir().unwrap().join("notes");
        let file = folder.join("trusted.md");
        let target = TrustedTarget {
            path: folder.clone(),
            kind: TargetKind::Folder,
        };
        assert!(targets_allow(std::slice::from_ref(&target), &file));
        assert!(targets_allow(
            std::slice::from_ref(&target),
            &folder.join("nested/document.md")
        ));
        assert!(!targets_allow(
            &[target],
            &folder.with_file_name("notes-external").join("evil.md")
        ));
        let target = TrustedTarget {
            path: file.clone(),
            kind: TargetKind::File,
        };
        assert!(targets_allow(std::slice::from_ref(&target), &file));
        assert!(!targets_allow(&[target], &folder.join("other.md")));
    }

    #[test]
    fn malformed_or_document_relative_trust_is_ignored() {
        assert!(parse_targets("not json").is_empty());
        assert!(parse_targets(r#"[{"path":"note.md","kind":"file"}]"#).is_empty());
        assert!(parse_targets(r#"[{"path":"note.md","kind":"anything"}]"#).is_empty());
    }

    #[test]
    fn script_detection_ignores_examples_and_plain_text() {
        assert!(contains_script("```mochi-button\n{}\n```"));
        assert!(contains_script("> ```mochi-button\n> {}\n> ```"));
        assert!(!contains_script("普通文字 mochi-button"));
        assert!(!contains_script(
            "````markdown\n```mochi-button\n{}\n```\n````"
        ));
        assert!(!contains_script("```python\nprint('mochi-button')\n```"));
    }

    #[test]
    fn marker_and_status_controls_are_independent() {
        for key in [MARKERS_KEY, STATUS_KEY] {
            let descriptor = crate::app_settings::descriptor(key).unwrap();
            assert_eq!(
                descriptor.default_value,
                crate::app_settings::SettingValue::Bool(true)
            );
        }
        assert_ne!(MARKERS_KEY, STATUS_KEY);
    }
}

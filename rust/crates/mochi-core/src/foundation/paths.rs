//! 目录名是磁盘协议的一部分，中文名称不能改成英文。

use std::path::{Path, PathBuf};

pub const MOCHI_DIR_NAME: &str = ".mochi";

// 库类型 / Agent 配置约定
pub const KNOWLEDGE_BASE_TYPE_NAME: &str = "知识库";
pub const AGENT_CONFIG_DIR: &str = "Agent配置";
pub const LEGACY_AGENT_CONFIG_DIR: &str = "AI提示词";
pub const SCHEDULE_DIR_NAME: &str = "schedule";
pub const INBOX_DIR_NAME: &str = "收件箱";

pub const AGENT_CONFIG_SECTIONS: [&str; 5] = ["Agents", "Skills", "Tools", "MCPs", "QuickActions"];

pub fn mochi_dir(ws: impl AsRef<Path>) -> PathBuf {
    ws.as_ref().join(MOCHI_DIR_NAME)
}

pub fn config_file(ws: impl AsRef<Path>) -> PathBuf {
    mochi_dir(ws).join("config.json")
}

pub fn sidebar_file(ws: impl AsRef<Path>) -> PathBuf {
    mochi_dir(ws).join("sidebar.json")
}

pub fn ai_permissions_file(ws: impl AsRef<Path>) -> PathBuf {
    mochi_dir(ws).join("ai-permissions.json")
}

pub fn library_types_file(ws: impl AsRef<Path>) -> PathBuf {
    mochi_dir(ws).join("library-types.json")
}

pub fn libraries_file(ws: impl AsRef<Path>) -> PathBuf {
    mochi_dir(ws).join("libraries.json")
}

/// 工作区内映射到外部目录的只读展示配置。外部文件本身不写入工作区。
pub fn mapped_folders_file(ws: impl AsRef<Path>) -> PathBuf {
    mochi_dir(ws).join("mapped-folders.json")
}

/// Git 仓库目录（位于 `.mochi/git`，不放在根目录 `.git`），打开时需写入 `core.worktree` 自愈。
pub fn git_dir(ws: impl AsRef<Path>) -> PathBuf {
    mochi_dir(ws).join("git")
}

pub fn index_db(ws: impl AsRef<Path>) -> PathBuf {
    mochi_dir(ws).join("index.db")
}

/// 反斜杠 → 正斜杠（旧版所有持久化相对路径均为正斜杠）。
pub fn to_forward_slashes(path: &str) -> String {
    path.replace('\\', "/")
}

/// 仅将有损路径显示值中的反斜杠换为正斜杠，不规范化路径或改变大小写。
pub fn forward_slash_path(path: &Path) -> String {
    to_forward_slashes(&path.to_string_lossy())
}

/// 剥离字符串形式的 Windows 扩展路径前缀（`\\?\UNC\server\share` → `\\server\share`、`\\?\C:\...` → `C:\...`、`//?/...` → `...`）。
pub fn strip_verbatim_str(raw: &str) -> std::borrow::Cow<'_, str> {
    if let Some(unc) = raw
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| raw.strip_prefix("//?/UNC/"))
    {
        std::borrow::Cow::Owned(format!(r"\\{unc}"))
    } else if let Some(rest) = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
    {
        std::borrow::Cow::Borrowed(rest)
    } else {
        std::borrow::Cow::Borrowed(raw)
    }
}

/// 剥离 Windows 磁盘/UNC 扩展前缀，保留原生路径中的非 Unicode 字节。
pub fn strip_verbatim_prefix(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use std::path::{Component, Prefix};
        // Persisted sidecar paths can spell the prefix as //?/C:/... . Rust's
        // native Prefix parser requires backslashes for verbatim prefixes.
        let mut wide: Vec<_> = path
            .as_os_str()
            .encode_wide()
            .map(|unit| {
                if unit == b'/' as u16 {
                    b'\\' as u16
                } else {
                    unit
                }
            })
            .collect();
        if wide.starts_with(&[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16])
            && wide.get(4..8).is_some_and(|segment| {
                segment.iter().zip(b"UNC\\").all(|(unit, expected)| {
                    *unit <= u8::MAX as u16 && (*unit as u8).eq_ignore_ascii_case(expected)
                })
            })
        {
            wide[4..8].copy_from_slice(&[b'U' as u16, b'N' as u16, b'C' as u16, b'\\' as u16]);
        }
        let native = PathBuf::from(std::ffi::OsString::from_wide(&wide));
        let mut components = native.components();
        let mut out = match components.next() {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::VerbatimDisk(drive) => PathBuf::from(format!("{}:", drive as char)),
                Prefix::VerbatimUNC(server, share) => {
                    let mut value = std::ffi::OsString::from(r"\\");
                    value.push(server);
                    value.push(r"\");
                    value.push(share);
                    PathBuf::from(value)
                }
                _ => return path.to_path_buf(),
            },
            _ => return path.to_path_buf(),
        };
        for component in components {
            out.push(component.as_os_str());
        }
        out
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// 统一为当前操作系统的原生路径分隔符（Windows 下剥离 `\\?\` 前缀并统一为 `\`，非 Windows 下统一为 `/`）。
pub fn to_native_separators(raw: &str) -> String {
    #[cfg(windows)]
    {
        let replaced = raw.replace('/', "\\");
        strip_verbatim_str(&replaced).into_owned()
    }
    #[cfg(not(windows))]
    {
        to_forward_slashes(raw)
    }
}

pub fn normalize_native_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        let stripped = strip_verbatim_prefix(path);
        PathBuf::from(std::ffi::OsString::from_wide(
            &stripped
                .as_os_str()
                .encode_wide()
                .map(|unit| {
                    if unit == b'/' as u16 {
                        b'\\' as u16
                    } else {
                        unit
                    }
                })
                .collect::<Vec<_>>(),
        ))
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// 判断路径中是否包含 `..`（`Component::ParentDir`）越界组件。
pub fn contains_parent_dir(path: &Path) -> bool {
    path.components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
}

/// 纯词法级路径规范化：不访问磁盘，消解 `.` 与可回退的 `..`，并剥离 Windows `\\?\` 前缀。
pub fn normalize_lexical_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let stripped = strip_verbatim_prefix(path);
    let mut out = PathBuf::new();
    let mut rooted = false;
    for comp in stripped.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => {
                out.push(comp.as_os_str());
                rooted = true;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                let can_pop = out
                    .components()
                    .next_back()
                    .is_some_and(|last| matches!(last, Component::Normal(_)));
                if can_pop {
                    out.pop();
                } else if !rooted {
                    out.push("..");
                }
            }
            Component::Normal(seg) => out.push(seg),
        }
    }
    out
}

/// 应用的词法路径大小写约定：Windows 忽略大小写，Unix 保留大小写。
/// 不查询磁盘，也不识别硬链接或启用了大小写敏感性的 Windows 目录。
pub fn component_key(value: &std::ffi::OsStr) -> std::ffi::OsString {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        let mut folded = Vec::new();
        for value in char::decode_utf16(value.encode_wide()) {
            match value {
                Ok(value) => {
                    for lower in value.to_lowercase() {
                        folded.extend_from_slice(lower.encode_utf16(&mut [0; 2]));
                    }
                }
                Err(value) => folded.push(value.unpaired_surrogate()),
            }
        }
        std::ffi::OsString::from_wide(&folded)
    }
    #[cfg(not(windows))]
    {
        value.to_os_string()
    }
}

pub fn path_component_eq(left: std::path::Component<'_>, right: std::path::Component<'_>) -> bool {
    component_key(left.as_os_str()) == component_key(right.as_os_str())
}

pub fn path_components_key(path: &Path) -> Vec<std::ffi::OsString> {
    normalize_lexical_path(path)
        .components()
        .map(|component| component_key(component.as_os_str()))
        .collect()
}

/// UTF-8 配置/索引使用的路径键。协议路径应在调用方保持各自的格式约定。
pub fn path_key(path: impl AsRef<Path>) -> String {
    let normalized = normalize_lexical_path(path.as_ref());
    let value = component_key(normalized.as_os_str())
        .to_string_lossy()
        .into_owned();
    #[cfg(windows)]
    {
        to_forward_slashes(&value)
    }
    #[cfg(not(windows))]
    {
        value
    }
}

/// 词法包含关系；不解析符号链接。访问权限检查应先 canonicalize。
pub fn path_is_within(root: &Path, target: &Path) -> bool {
    let root_clean = normalize_lexical_path(root);
    let target_clean = normalize_lexical_path(target);
    let mut target_components = target_clean.components();
    root_clean.components().all(|root_component| {
        target_components
            .next()
            .is_some_and(|target_component| path_component_eq(root_component, target_component))
    })
}

pub fn paths_equal(left: impl AsRef<Path>, right: impl AsRef<Path>) -> bool {
    let left_clean = normalize_lexical_path(left.as_ref());
    let right_clean = normalize_lexical_path(right.as_ref());
    let mut left_components = left_clean.components();
    let mut right_components = right_clean.components();
    loop {
        match (left_components.next(), right_components.next()) {
            (Some(l), Some(r)) if path_component_eq(l, r) => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// `paths_equal` 的兼容名称。
pub use self::paths_equal as same_path;

/// 解析磁盘路径后移除 Windows 扩展前缀；I/O 错误原样返回。
pub fn canonicalize_without_extended_prefix(path: &Path) -> std::io::Result<PathBuf> {
    path.canonicalize().map(|path| strip_verbatim_prefix(&path))
}

/// 基于 symlink_metadata 的元数据，识别符号链接及 Windows junction/reparse point。
pub fn is_link_or_junction(metadata: &std::fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 按应用的词法比较规则剥离前缀，保留剩余路径的原始拼写。
pub fn strip_path_prefix(path: &Path, parent: &Path) -> Option<PathBuf> {
    let path = normalize_lexical_path(path);
    let parent = normalize_lexical_path(parent);
    let mut components = path.components();
    for expected in parent.components() {
        if !path_component_eq(components.next()?, expected) {
            return None;
        }
    }
    Some(components.collect())
}

/// 生成与旧版同形的随机库 ID：`${typeId}-${Date.now()}-${rand9}`。
pub fn new_library_id(type_id: &str) -> String {
    format!(
        "{type_id}-{}-{}",
        crate::jstime::now_millis(),
        random_base36(9)
    )
}

/// 随机 base36 串。对齐 JS 的 `Math.random().toString(36).slice(2, N)`。
///
/// 通过 `RandomState` 获取由 OS 播种的哈希器，可省去 `rand` 依赖；
/// 这些 ID 仅用于避免同毫秒内碰撞，无密码学安全性要求。
pub fn random_base36(len: usize) -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    (0..len)
        .map(|i| ALPHABET[rand_index(ALPHABET.len(), i)] as char)
        .collect()
}

fn rand_index(len: usize, salt: usize) -> usize {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let mut h = RandomState::new().build_hasher();
    h.write_usize(len ^ salt);
    (h.finish() % len as u64) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_matches_electron() {
        let ws = Path::new("D:\\mochi");
        assert!(mochi_dir(ws).ends_with(".mochi"));
        assert!(config_file(ws).ends_with("config.json"));
        assert!(git_dir(ws).ends_with("git"));
        assert!(index_db(ws).ends_with("index.db"));
        // 全部挂在 .mochi 下，不散落到工作区根目录
        for p in [
            config_file(ws),
            sidebar_file(ws),
            ai_permissions_file(ws),
            library_types_file(ws),
            libraries_file(ws),
            git_dir(ws),
            index_db(ws),
        ] {
            assert_eq!(
                p.parent().unwrap(),
                mochi_dir(ws),
                "{} 不在 .mochi 下",
                p.display()
            );
        }
    }

    #[test]
    fn forward_slashes() {
        assert_eq!(
            to_forward_slashes("知识库\\计算机通识\\a.md"),
            "知识库/计算机通识/a.md"
        );
        assert_eq!(to_forward_slashes("already/ok"), "already/ok");
        assert_eq!(
            forward_slash_path(Path::new(r"C:\Folder\..\Mixed Case\note.md")),
            "C:/Folder/../Mixed Case/note.md"
        );
        assert_eq!(
            to_forward_slashes(r"\\server\share\note.md"),
            "//server/share/note.md"
        );
        assert_eq!(
            to_forward_slashes(r"file:\C:\A%20B\note.md"),
            "file:/C:/A%20B/note.md"
        );
    }

    #[test]
    fn lexical_paths_keep_leading_parents_and_component_boundaries() {
        assert_eq!(
            normalize_lexical_path(Path::new("../../a/../b")),
            Path::new("../../b")
        );
        assert!(paths_equal(Path::new("a/./b/../c"), Path::new("a/c")));
        assert!(!path_is_within(Path::new("a/b"), Path::new("a/b-old/c")));
        assert_eq!(
            strip_path_prefix(Path::new("a/b/c"), Path::new("a/b")),
            Some(PathBuf::from("c"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn native_unix_paths_preserve_case_backslashes_and_non_unicode_bytes() {
        use std::os::unix::ffi::OsStrExt;
        let a = Path::new(std::ffi::OsStr::from_bytes(b"a\\b/\xff"));
        let b = Path::new(std::ffi::OsStr::from_bytes(b"a\\b/\xfe"));
        assert_eq!(normalize_native_path(a), a);
        assert_eq!(strip_verbatim_prefix(a), a);
        assert!(!paths_equal(a, b));
        assert!(!paths_equal(Path::new("Notes"), Path::new("notes")));
        assert!(!paths_equal(Path::new(r"a\b"), Path::new("a/b")));
    }

    #[cfg(unix)]
    #[test]
    fn lexical_containment_does_not_resolve_a_link() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("link")).unwrap();
        let link = root.path().join("link");
        assert!(is_link_or_junction(
            &std::fs::symlink_metadata(&link).unwrap()
        ));
        assert!(path_is_within(root.path(), &link));
        assert!(!path_is_within(root.path(), &link.canonicalize().unwrap()));
    }

    #[cfg(windows)]
    #[test]
    fn windows_containment_is_case_insensitive_and_component_bounded() {
        let root = Path::new(r"C:\\Users\\Example\\Notes");
        assert!(path_is_within(
            root,
            Path::new(r"c:\\users\\example\\notes\\inside.md")
        ));
        assert!(paths_equal(root, Path::new(r"c:\\USERS\\EXAMPLE\\NOTES")));
        assert!(!path_is_within(
            root,
            Path::new(r"C:\\Users\\Example\\Notes-old\\outside.md")
        ));
    }

    #[cfg(windows)]
    #[test]
    fn native_separators_strip_verbatim_and_unify_slashes() {
        assert_eq!(
            to_native_separators(r"D:\mochi/知识库/英语\英语学习.mcb"),
            r"D:\mochi\知识库\英语\英语学习.mcb"
        );
        assert_eq!(
            to_native_separators(r"\\?\D:\mochi/知识库/笔记.md"),
            r"D:\mochi\知识库\笔记.md"
        );
        assert_eq!(
            to_native_separators(r"\\?\UNC\server\share/知识库/笔记.md"),
            r"\\server\share\知识库\笔记.md"
        );
        assert_eq!(
            normalize_native_path(Path::new(r"D:/mochi/知识库\笔记.md")),
            PathBuf::from(r"D:\mochi\知识库\笔记.md")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\UNC\server\share\笔记.md")),
            PathBuf::from(r"\\server\share\笔记.md")
        );
        assert!(paths_equal(
            Path::new(r"\\?\UNC\server\share\笔记.md"),
            Path::new(r"\\SERVER\SHARE\笔记.md")
        ));
    }

    #[cfg(windows)]
    #[test]
    fn windows_path_comparison_preserves_unpaired_surrogates() {
        use std::os::windows::ffi::OsStringExt;
        let a = PathBuf::from(std::ffi::OsString::from_wide(&[b'a' as u16, 0xd800]));
        let b = PathBuf::from(std::ffi::OsString::from_wide(&[b'a' as u16, 0xd801]));
        assert_eq!(normalize_native_path(&a), a);
        assert!(!paths_equal(&a, &b));
    }

    #[cfg(windows)]
    #[test]
    fn persisted_verbatim_paths_match_native_disk_and_unc_spellings() {
        let native = Path::new(r"\\?\C:\workspace\.a.md.sub\child.md");
        let persisted = Path::new("//?/C:/workspace/.a.md.sub/child.md");
        assert!(paths_equal(native, persisted));
        assert_eq!(
            strip_verbatim_prefix(persisted),
            PathBuf::from(r"C:\workspace\.a.md.sub\child.md")
        );
        assert_eq!(
            strip_path_prefix(persisted, Path::new(r"\\?\C:\workspace\.a.md.sub")),
            Some(PathBuf::from("child.md"))
        );
        assert!(paths_equal(
            Path::new("//?/unc/server/share/notes/a.md"),
            Path::new(r"\\server\share\notes\a.md")
        ));
    }

    #[test]
    fn library_id_shape() {
        let id = new_library_id("knowledge-base");
        let rest = id.strip_prefix("knowledge-base-").expect("缺前缀: {id}");
        let (ts, rand) = rest.rsplit_once('-').expect("缺随机段: {id}");
        assert!(ts.parse::<i64>().is_ok(), "时间戳段不是数字: {ts}");
        assert_eq!(rand.len(), 9, "随机段应为 9 位: {rand}");
        assert!(rand
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
    }

    #[test]
    fn library_ids_do_not_collide_within_one_millisecond() {
        let ids: std::collections::HashSet<_> = (0..200).map(|_| new_library_id("kb")).collect();
        assert!(
            ids.len() > 190,
            "随机性不足，200 次生成只得到 {} 个不同 ID",
            ids.len()
        );
    }
}

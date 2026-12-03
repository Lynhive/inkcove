use std::io::ErrorKind;

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};

use super::CommentAnchor;
use crate::{files::FileService, json2};

const VERSION: u32 = 1;
const RGB_MASK: u32 = 0x00ff_ffff;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeadingColor {
    pub anchor: CommentAnchor,
    pub color: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineColorFile {
    pub version: u32,
    pub source_path: String,
    pub headings: Vec<HeadingColor>,
}

impl OutlineColorFile {
    pub fn empty(source_path: &str) -> Self {
        Self {
            version: VERSION,
            source_path: source_path.to_owned(),
            headings: Vec::new(),
        }
    }
}

fn outline_file_name(value: &str) -> String {
    let mut name = String::with_capacity(value.len());
    for ch in value.chars() {
        if "<>:\"/\\|?*%".contains(ch) || (ch as u32) < 0x20 {
            use std::fmt::Write;
            write!(name, "%{:02X}", ch as u32).expect("写入字符串不会失败");
        } else {
            name.push(ch);
        }
    }
    name
}

/// `<dir>/.outline-colors/<文件名>.json`，非法字符和 `%` 使用百分号编码。
pub fn outline_color_sidecar_path(source_path: &str) -> String {
    let normalized = crate::paths::to_forward_slashes(source_path);
    match normalized.rfind('/') {
        Some(slash) => format!(
            "{}/.outline-colors/{}.json",
            &normalized[..slash],
            outline_file_name(&normalized[slash + 1..])
        ),
        None => format!("./.outline-colors/{}.json", outline_file_name(&normalized)),
    }
}

fn read_outline_colors(source_path: &str) -> Result<Option<OutlineColorFile>> {
    let path = outline_color_sidecar_path(source_path);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("无法读取大纲颜色：{path}")),
    };
    let file: OutlineColorFile =
        serde_json::from_str(&text).with_context(|| format!("大纲颜色文件损坏：{path}"))?;
    ensure!(
        file.version == VERSION,
        "不支持的大纲颜色版本：{}",
        file.version
    );
    Ok(Some(file))
}

/// 缺失时返回空数据；其余读取和格式错误保留给调用方，避免将损坏的数据覆盖为空集。
pub fn load_outline_colors(source_path: &str) -> Result<OutlineColorFile> {
    let mut file =
        read_outline_colors(source_path)?.unwrap_or_else(|| OutlineColorFile::empty(source_path));
    // 文件可以随文档一起移动，调用方提供的路径是当前身份。
    file.source_path = source_path.to_owned();
    for heading in &mut file.headings {
        heading.color &= RGB_MASK;
    }
    Ok(file)
}

/// 原子写入文档的大纲颜色；没有颜色且没有伴生文件时保持空操作。
pub fn save_outline_colors(
    source_path: &str,
    mut headings: Vec<HeadingColor>,
) -> Result<OutlineColorFile> {
    for heading in &mut headings {
        heading.color &= RGB_MASK;
    }
    let file = OutlineColorFile {
        headings,
        ..OutlineColorFile::empty(source_path)
    };
    let existing = read_outline_colors(source_path)?;
    if existing.as_ref() == Some(&file) || (existing.is_none() && file.headings.is_empty()) {
        return Ok(file);
    }
    let path = outline_color_sidecar_path(source_path);
    let text = format!("{}\n", json2::serialize(&file)?);
    FileService::new()
        .write_file_safe(&path, &text)
        .with_context(|| format!("无法保存大纲颜色：{path}"))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    struct Temp {
        root: crate::test_support::TempWorkspace,
    }

    impl Temp {
        fn new() -> Self {
            let root = crate::test_support::TempWorkspace::new("mochi-outline-colors-");
            Self { root }
        }

        fn doc(&self, name: &str) -> String {
            crate::paths::to_forward_slashes(&self.root.join(name).to_string_lossy())
        }

        fn write_raw(&self, doc: &str, content: &str) -> PathBuf {
            let path = PathBuf::from(outline_color_sidecar_path(doc));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, content).unwrap();
            path
        }
    }

    fn heading(color: u32) -> HeadingColor {
        HeadingColor {
            anchor: CommentAnchor {
                kind: "text".into(),
                selected_text: "标题".into(),
                block_text: "标题".into(),
                block_type: "heading".into(),
                block_index: 2,
                start_offset: 0,
                end_offset: 2,
                prefix: "前文".into(),
                suffix: "后文".into(),
            },
            color,
        }
    }

    #[test]
    fn paths_are_document_local_and_use_sanitized_names() {
        assert_eq!(
            outline_color_sidecar_path("D:\\ws\\知识库\\笔记.md"),
            "D:/ws/知识库/.outline-colors/笔记.md.json"
        );
        assert_eq!(
            outline_color_sidecar_path("a:<>b.md"),
            "./.outline-colors/a%3A%3C%3Eb.md.json"
        );
        assert_eq!(
            outline_color_sidecar_path("a%3Ab\u{7}.md"),
            "./.outline-colors/a%253Ab%07.md.json"
        );
        assert_eq!(
            outline_color_sidecar_path("/note.md"),
            "/.outline-colors/note.md.json"
        );
    }

    #[test]
    fn missing_data_loads_and_saves_empty_without_creating_files() {
        let temp = Temp::new();
        let doc = temp.doc("empty.md");
        assert_eq!(
            load_outline_colors(&doc).unwrap(),
            OutlineColorFile::empty(&doc)
        );
        assert_eq!(
            save_outline_colors(&doc, Vec::new()).unwrap(),
            OutlineColorFile::empty(&doc)
        );
        assert!(!temp.root.join(".outline-colors").exists());
    }

    #[test]
    fn colors_round_trip_with_anchor_and_rgb_mask_without_touching_markdown() {
        let temp = Temp::new();
        let doc = temp.doc("笔记.md");
        let body = b"# heading\r\n\r\n**body**";
        std::fs::write(&doc, body).unwrap();
        let saved = save_outline_colors(&doc, vec![heading(0xff28_78c7)]).unwrap();
        assert_eq!(saved.headings, vec![heading(0x2878c7)]);
        assert_eq!(load_outline_colors(&doc).unwrap(), saved);
        assert_eq!(std::fs::read(&doc).unwrap(), body);
        let text = std::fs::read_to_string(outline_color_sidecar_path(&doc)).unwrap();
        assert!(text.ends_with("}\n"));
        assert!(!text.contains("\r\n"));
        assert!(text.contains("\n  \"version\": 1"));
        assert!(text.contains("\"blockText\": \"标题\""));
        assert!(!text.contains("\"id\""));
    }

    #[test]
    fn unchanged_colors_preserve_file_bytes_and_clearing_persists() {
        let temp = Temp::new();
        let doc = temp.doc("unchanged.md");
        let file = OutlineColorFile {
            headings: vec![heading(0x2878c7)],
            ..OutlineColorFile::empty(&doc)
        };
        let raw = serde_json::to_string(&file).unwrap();
        let path = temp.write_raw(&doc, &raw);
        assert_eq!(
            save_outline_colors(&doc, file.headings.clone()).unwrap(),
            file
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        save_outline_colors(&doc, Vec::new()).unwrap();
        assert!(path.is_file());
        assert!(load_outline_colors(&doc).unwrap().headings.is_empty());
    }

    #[test]
    fn invalid_data_fails_loading_and_cannot_be_silently_overwritten() {
        let temp = Temp::new();
        let doc = temp.doc("invalid.md");
        for raw in [
            "{broken",
            r#"{"version":1,"sourcePath":"old.md","headings":[{"color":42}]}"#,
            r#"{"version":2,"sourcePath":"old.md","headings":[]}"#,
        ] {
            let path = temp.write_raw(&doc, raw);
            assert!(load_outline_colors(&doc).is_err());
            assert!(save_outline_colors(&doc, vec![heading(0x2878c7)]).is_err());
            assert_eq!(std::fs::read_to_string(path).unwrap(), raw);
        }
    }

    #[test]
    fn read_errors_are_not_treated_as_missing_data() {
        let temp = Temp::new();
        let doc = temp.doc("blocked.md");
        let path = PathBuf::from(outline_color_sidecar_path(&doc));
        std::fs::create_dir_all(&path).unwrap();
        assert!(load_outline_colors(&doc).is_err());
        assert!(save_outline_colors(&doc, Vec::new()).is_err());
        assert!(path.is_dir());
        std::fs::remove_dir(path).unwrap();
    }

    #[test]
    fn load_uses_current_document_path_and_masks_legacy_alpha_bits() {
        let temp = Temp::new();
        let doc = temp.doc("moved.md");
        let file = OutlineColorFile {
            headings: vec![heading(0xff28_78c7)],
            ..OutlineColorFile::empty("old.md")
        };
        temp.write_raw(&doc, &serde_json::to_string(&file).unwrap());
        let loaded = load_outline_colors(&doc).unwrap();
        assert_eq!(loaded.source_path, doc);
        assert_eq!(loaded.headings, vec![heading(0x2878c7)]);
        save_outline_colors(&doc, loaded.headings).unwrap();
        let stored: OutlineColorFile = serde_json::from_str(
            &std::fs::read_to_string(outline_color_sidecar_path(&doc)).unwrap(),
        )
        .unwrap();
        assert_eq!(stored.source_path, doc);
        assert_eq!(stored.headings, vec![heading(0x2878c7)]);
    }

    #[test]
    fn colors_follow_document_moves_and_format_upgrades() {
        let temp = Temp::new();
        let from = temp.doc("旧.md");
        let to = temp.doc("destination/new.mc");
        let body = b"# heading\r\n\r\n**body**";
        std::fs::write(&from, body).unwrap();
        let file = save_outline_colors(&from, vec![heading(0x2878c7)]).unwrap();
        let mut value = serde_json::to_value(&file).unwrap();
        value["custom"] = 7.into();
        temp.write_raw(&from, &value.to_string());
        std::fs::create_dir(Path::new(&to).parent().unwrap()).unwrap();

        crate::rename::with_companions(Path::new(&from), Path::new(&to)).unwrap();

        assert!(!Path::new(&from).exists());
        assert!(!Path::new(&outline_color_sidecar_path(&from)).exists());
        assert_eq!(std::fs::read(&to).unwrap(), body);
        let loaded = load_outline_colors(&to).unwrap();
        assert_eq!(loaded.source_path, to);
        assert_eq!(loaded.headings, file.headings);
        let stored: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(outline_color_sidecar_path(&to)).unwrap(),
        )
        .unwrap();
        assert_eq!(stored["sourcePath"], to);
        assert_eq!(stored["custom"], 7);
    }

    #[test]
    fn outline_collision_is_checked_before_moving_document() {
        let temp = Temp::new();
        let from = temp.doc("old.md");
        let to = temp.doc("new.md");
        std::fs::write(&from, b"original").unwrap();
        save_outline_colors(&from, vec![heading(0x2878c7)]).unwrap();
        let existing = save_outline_colors(&to, vec![heading(0xe11d48)]).unwrap();

        assert!(crate::rename::with_companions(Path::new(&from), Path::new(&to)).is_err());

        assert_eq!(std::fs::read(&from).unwrap(), b"original");
        assert!(!Path::new(&to).exists());
        assert_eq!(load_outline_colors(&to).unwrap(), existing);
        assert_eq!(
            load_outline_colors(&from).unwrap().headings,
            vec![heading(0x2878c7)]
        );
    }

    #[test]
    fn malformed_outline_data_prevents_rename_without_modifying_document() {
        let temp = Temp::new();
        let from = temp.doc("old.md");
        let to = temp.doc("new.md");
        std::fs::write(&from, b"original").unwrap();
        let path = temp.write_raw(&from, "{broken");

        assert!(crate::rename::with_companions(Path::new(&from), Path::new(&to)).is_err());

        assert_eq!(std::fs::read(&from).unwrap(), b"original");
        assert!(!Path::new(&to).exists());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{broken");
    }

    #[test]
    fn rename_between_distinct_hyphen_names_moves_separate_sidecar() {
        let temp = Temp::new();
        let from = temp.doc("a--b.md");
        let to = temp.doc("a-b.md");
        std::fs::write(&from, b"original").unwrap();
        save_outline_colors(&from, vec![heading(0x2878c7)]).unwrap();
        assert_ne!(
            outline_color_sidecar_path(&from),
            outline_color_sidecar_path(&to)
        );

        crate::rename::with_companions(Path::new(&from), Path::new(&to)).unwrap();

        assert_eq!(std::fs::read(&to).unwrap(), b"original");
        assert!(!Path::new(&from).exists());
        assert!(!Path::new(&outline_color_sidecar_path(&from)).exists());
        let stored: OutlineColorFile = serde_json::from_str(
            &std::fs::read_to_string(outline_color_sidecar_path(&to)).unwrap(),
        )
        .unwrap();
        assert_eq!(stored.source_path, to);
        assert_eq!(stored.headings, vec![heading(0x2878c7)]);
    }

    #[test]
    fn coexisting_hyphen_names_keep_independent_colors() {
        let temp = Temp::new();
        let first = temp.doc("a--b.md");
        let second = temp.doc("a-b.md");
        std::fs::write(&first, b"# first").unwrap();
        std::fs::write(&second, b"# second").unwrap();
        assert_ne!(
            outline_color_sidecar_path(&first),
            outline_color_sidecar_path(&second)
        );

        let first_file = save_outline_colors(&first, vec![heading(0x2878c7)]).unwrap();
        let second_file = save_outline_colors(&second, vec![heading(0xe11d48)]).unwrap();

        assert_eq!(load_outline_colors(&first).unwrap(), first_file);
        assert_eq!(load_outline_colors(&second).unwrap(), second_file);
    }

    #[test]
    #[cfg(windows)]
    fn locked_outline_sidecar_rolls_back_document_move() {
        use std::os::windows::fs::OpenOptionsExt;

        let temp = Temp::new();
        let from = temp.doc("old.md");
        let to = temp.doc("new.md");
        std::fs::write(&from, b"original").unwrap();
        let file = save_outline_colors(&from, vec![heading(0x2878c7)]).unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(outline_color_sidecar_path(&from))
            .unwrap();

        assert!(crate::rename::with_companions(Path::new(&from), Path::new(&to)).is_err());

        assert_eq!(std::fs::read(&from).unwrap(), b"original");
        assert!(!Path::new(&to).exists());
        assert_eq!(load_outline_colors(&from).unwrap(), file);
        drop(lock);
    }
}

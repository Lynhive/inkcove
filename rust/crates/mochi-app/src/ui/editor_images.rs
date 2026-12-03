//! 笔记图片与 Electron 版使用相同的 ./assets/ 路径约定。
use anyhow::{ensure, Context};
use std::{
    io::Write,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

pub fn store(note: &Path, bytes: &[u8]) -> anyhow::Result<String> {
    ensure!(
        super::imginfo::dimensions_from_bytes(bytes).is_some(),
        "{}",
        mochi_i18n::text("ui.editor_images.error.unreadable")
    );
    let extension = if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        "jpg"
    } else if bytes.starts_with(b"GIF") {
        "gif"
    } else if bytes.starts_with(b"BM") {
        "bmp"
    } else if super::imginfo::looks_like_svg(bytes) {
        "svg"
    } else {
        "webp"
    };
    let directory = note
        .parent()
        .context(mochi_i18n::text(
            "ui.editor_images.error.directory_unavailable",
        ))?
        .join("assets");
    std::fs::create_dir_all(&directory)?;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    let name = format!(
        "{time}-{}-{}.{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        extension
    );
    let path = directory.join(&name);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    if let Err(error) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(error.into());
    }
    Ok(format!("./assets/{name}"))
}

fn is_html_img_tag(source: &str) -> bool {
    let s = source.trim();
    s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("<img"))
        && s[4..].chars().next().is_some_and(char::is_whitespace)
        && s.ends_with('>')
}

pub fn html(source: &str) -> Option<(String, String, Option<String>)> {
    let source = source.trim();
    if !is_html_img_tag(source) {
        return None;
    }
    let src = super::containers::attribute(source, "src")?;
    let alt = super::containers::attribute(source, "alt").unwrap_or_default();
    let width = super::containers::attribute(source, "width")
        .or_else(|| {
            super::containers::attribute(source, "style")?
                .split(';')
                .find_map(|p| {
                    let p = p.trim();
                    p.get(..6)
                        .filter(|k| k.eq_ignore_ascii_case("width:"))
                        .map(|_| p[6..].trim().to_owned())
                })
        })
        .filter(|w| parse_width(w, 100.0).is_some());
    Some((alt, src, width))
}

fn is_image_target_path(target: &str) -> bool {
    let base = target.split(['#', '?']).next().unwrap_or(target).trim();
    let Some((_, ext)) = base.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "avif" | "ico"
    )
}

fn parse_obsidian_width(seg: &str) -> Option<String> {
    let seg = seg.trim();
    if parse_width(seg, 1000.0).is_some() {
        return Some(seg.to_owned());
    }
    let (w, h) = seg.split_once(['x', 'X'])?;
    let w_num = w.trim().parse::<u32>().ok().filter(|&n| n > 0)?;
    let _h_num = h.trim().parse::<u32>().ok().filter(|&n| n > 0)?;
    Some(w_num.to_string())
}

/// 解析独占一行的 Obsidian 双链图片 `![[path.png]]` / `![[path.png|400]]` / `![[path.png|说明|400]]`。
/// 非图片扩展名（如 `![[笔记]]`、`![[数据.base]]`）严格返回 `None`。
pub fn wiki(source: &str) -> Option<(String, String, Option<String>)> {
    let s = source.trim();
    let inner = s.strip_prefix("![[")?.strip_suffix("]]")?;
    if inner.contains("]]") || inner.contains("![[") {
        return None;
    }
    let parts: Vec<&str> = inner.split('|').collect();
    let target = parts.first()?.trim();
    if target.is_empty() || !is_image_target_path(target) {
        return None;
    }
    let (alt, width) = match parts.len() {
        1 => (String::new(), None),
        2 => {
            if let Some(w) = parse_obsidian_width(parts[1]) {
                (String::new(), Some(w))
            } else {
                (parts[1].trim().to_owned(), None)
            }
        }
        _ => {
            let last = parts[parts.len() - 1];
            if let Some(w) = parse_obsidian_width(last) {
                (
                    parts[1..parts.len() - 1].join("|").trim().to_owned(),
                    Some(w),
                )
            } else {
                (parts[1..].join("|").trim().to_owned(), None)
            }
        }
    };
    Some((alt, target.to_owned(), width))
}

pub fn parse_width(value: &str, available: f32) -> Option<f32> {
    let value = value.trim();
    let (number, scale) = if let Some(percent) = value.strip_suffix('%') {
        (percent, available / 100.0)
    } else {
        (value.strip_suffix("px").unwrap_or(value), 1.0)
    };
    number
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite() && *n > 0.0)
        .map(|n| (n * scale).min(available).max(1.0))
}

pub fn resize(buffer: &mut super::editor::TextBuffer, start: usize, width: &str) -> bool {
    let width = width.trim();
    if parse_width(width, 1000.0).is_none() {
        return false;
    }
    let parsed = super::document::parse_ranged(buffer.text());
    let Some(block) = parsed.blocks.iter().find(|b| b.start == start) else {
        return false;
    };
    let super::document::Block::Image {
        alt,
        src,
        width: current,
    } = &block.block
    else {
        return false;
    };
    if current.as_deref().unwrap_or("100%").trim() == width {
        return true;
    }
    let raw = &buffer.text()[block.start..block.end];
    let trimmed_raw = raw.trim();
    let image = if is_html_img_tag(trimmed_raw) {
        static WIDTH: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let pattern = WIDTH.get_or_init(|| {
            regex::Regex::new(r#"(?i)\s+width\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+)"#).unwrap()
        });
        let stripped = pattern.replace_all(raw, "");
        let at = stripped.rfind('>').unwrap();
        let at = if stripped[..at].ends_with('/') {
            at - 1
        } else {
            at
        };
        format!(
            "{} width=\"{}\"{}",
            &stripped[..at],
            super::containers::escape(width),
            &stripped[at..]
        )
    } else if trimmed_raw.starts_with("![[") && trimmed_raw.ends_with("]]") {
        if alt.is_empty() {
            format!("![[{src}|{width}]]")
        } else {
            format!("![[{src}|{alt}|{width}]]")
        }
    } else {
        format!(
            "<img src=\"{}\" alt=\"{}\" width=\"{}\">",
            super::containers::escape(src),
            super::containers::escape(alt),
            super::containers::escape(width)
        )
    };
    if raw != image {
        buffer.replace_range_select(block.start..block.end, &image, 0..0);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_image_writes_never_overwrite_each_other_or_the_note() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let note = root.join("墨池-食用说明.mc");
        std::fs::write(&note, "原文必须保留").unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&1u32.to_be_bytes());
        png.extend_from_slice(&1u32.to_be_bytes());
        let first = store(&note, &png).unwrap();
        let second = store(&note, &png).unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read_to_string(&note).unwrap(), "原文必须保留");
        assert_eq!(
            std::fs::read(root.join(first.trim_start_matches("./"))).unwrap(),
            png
        );
        assert_eq!(
            std::fs::read(root.join(second.trim_start_matches("./"))).unwrap(),
            png
        );
    }

    #[test]
    fn electron_image_width_and_escaping_roundtrip_without_rewriting_other_content() {
        let source = "前文\r\n![示意图](./assets/test.png)\r\n后文";
        let mut buffer = super::super::editor::TextBuffer::new(source);
        let start = source.find("![").unwrap();
        assert!(resize(&mut buffer, start, "50%"));
        assert_eq!(
            html(buffer.text().lines().nth(1).unwrap()),
            Some((
                "示意图".into(),
                "./assets/test.png".into(),
                Some("50%".into())
            ))
        );
        assert!(buffer.text().starts_with("前文\r\n"));
        assert!(buffer.text().ends_with("\r\n后文"));
        assert_eq!(parse_width("50%", 600.0), Some(300.0));
        assert_eq!(parse_width("320px", 600.0), Some(320.0));
        buffer.undo();
        assert_eq!(buffer.text(), source);
    }

    #[test]
    fn repeating_image_width_preserves_source_saved_state_and_undo_history() {
        let markdown = "![图](a.png)";
        let mut unchanged = super::super::editor::TextBuffer::new(markdown);
        assert!(resize(&mut unchanged, 0, "100%"));
        assert_eq!(unchanged.text(), markdown);
        assert!(!unchanged.dirty());
        assert!(!unchanged.undo());

        let source = "前文\n<img width='320' data-original='kept' src='a.png'>\n后文";
        let start = source.find("<img").unwrap();
        let mut buffer = super::super::editor::TextBuffer::new(source);
        let revision = buffer.revision();
        assert!(resize(&mut buffer, start, " 320 "));
        assert_eq!(buffer.text(), source);
        assert_eq!(buffer.revision(), revision);
        assert!(!buffer.dirty());
        assert!(!buffer.undo());

        assert!(resize(&mut buffer, start, "400"));
        buffer.mark_saved();
        let saved = buffer.text().to_owned();
        let revision = buffer.revision();
        assert!(resize(&mut buffer, start, "400"));
        assert_eq!(buffer.text(), saved);
        assert_eq!(buffer.revision(), revision);
        assert!(!buffer.dirty());
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
        assert!(
            !buffer.undo(),
            "repeating a width must not add an undo step"
        );
    }

    #[test]
    fn angle_bracket_spaces_uppercase_img_and_obsidian_wiki_images_parse_and_resize() {
        let doc = concat!(
            "![截图](<./assets/my screen shot.png> \"标题\")\n\n",
            "<IMG SRC=\"./assets/upper.png\" ALT=\"大写\" WIDTH=\"360\">\n\n",
            "![[attachments/diagram.png|420]]\n\n",
            "![[attachments/photo.webp|说明文字|300x200]]\n\n",
            "![[普通笔记]]\n",
        );
        let parsed = super::super::document::parse_ranged(doc);
        let images: Vec<_> = parsed
            .blocks
            .iter()
            .filter_map(|b| match &b.block {
                super::super::document::Block::Image { alt, src, width } => {
                    Some((alt.as_str(), src.as_str(), width.as_deref()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            images,
            vec![
                ("截图", "./assets/my screen shot.png", None),
                ("大写", "./assets/upper.png", Some("360")),
                ("", "attachments/diagram.png", Some("420")),
                ("说明文字", "attachments/photo.webp", Some("300")),
            ]
        );
        // Non-image wikilink remains a Paragraph
        assert!(parsed.blocks.iter().any(
            |b| matches!(&b.block, super::super::document::Block::Paragraph(s) if s == "![[普通笔记]]")
        ));

        let mut wiki_buf =
            super::super::editor::TextBuffer::new("![[attachments/diagram.png|420]]");
        assert!(resize(&mut wiki_buf, 0, "500"));
        assert_eq!(wiki_buf.text(), "![[attachments/diagram.png|500]]");
    }
}

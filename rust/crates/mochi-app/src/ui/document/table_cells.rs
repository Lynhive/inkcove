//! 表格单元格内的图片语法解析与图文混排片段拆分。
//! 支持标准 Markdown `![alt](src)`、尖括号路径 `![alt](<my pic.png>)`、
//! HTML `<img src="..." width="...">` 与 Obsidian `![[img.png|200]]`。

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CellSegment {
    Text(String),
    Image {
        alt: String,
        src: String,
        width: Option<String>,
    },
}

/// 提取单元格内所有图片引用路径（用于排版前预读本地/远程图片尺寸）。
pub(crate) fn extract_cell_image_srcs(raw_cell: &str) -> Vec<String> {
    let decoded = crate::ui::table_edit::decode(raw_cell);
    if !may_contain_image(&decoded) {
        return Vec::new();
    }
    split_cell_segments(&decoded)
        .into_iter()
        .filter_map(|seg| match seg {
            CellSegment::Image { src, .. } => Some(src),
            CellSegment::Text(_) => None,
        })
        .collect()
}

pub(super) fn may_contain_image(decoded: &str) -> bool {
    decoded.contains("![") || contains_img_tag_ascii(decoded)
}

fn contains_img_tag_ascii(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.windows(4).any(|w| {
        w[0] == b'<'
            && w[1].eq_ignore_ascii_case(&b'i')
            && w[2].eq_ignore_ascii_case(&b'm')
            && w[3].eq_ignore_ascii_case(&b'g')
    })
}

/// 将已解码的单元格内容拆分为有序的文本片段与图片片段。
/// 行内代码（`` `...` ``）中的图片语法保持原样，不误判为图片。
pub(super) fn split_cell_segments(decoded: &str) -> Vec<CellSegment> {
    if !may_contain_image(decoded) {
        return vec![CellSegment::Text(decoded.to_owned())];
    }

    let mut out = Vec::new();
    let mut text_buf = String::new();
    let bytes = decoded.as_bytes();
    let mut i = 0usize;
    let code_spans = super::inline_code_spans(decoded);
    let comment_spans = super::inline_comment_spans(decoded);
    let mut code_index = 0usize;
    let mut comment_index = 0usize;

    let flush_text = |buf: &mut String, out: &mut Vec<CellSegment>| {
        let trimmed = buf.trim();
        if !trimmed.is_empty() {
            out.push(CellSegment::Text(trimmed.to_owned()));
        }
        buf.clear();
    };

    while i < bytes.len() {
        while code_spans.get(code_index).is_some_and(|span| i >= span.end) {
            code_index += 1;
        }
        while comment_spans
            .get(comment_index)
            .is_some_and(|span| i >= span.end)
        {
            comment_index += 1;
        }
        let protected = code_spans
            .get(code_index)
            .filter(|span| span.start <= i && i < span.end)
            .map(|span| span.end)
            .or_else(|| {
                comment_spans
                    .get(comment_index)
                    .filter(|span| span.start <= i && i < span.end)
                    .map(|span| span.end)
            });
        if let Some(end) = protected {
            text_buf.push_str(&decoded[i..end]);
            i = end;
            continue;
        }

        if decoded[i..].starts_with("![[") {
            if let Some((alt, src, width, consumed)) = parse_inline_wiki_image(&decoded[i..]) {
                flush_text(&mut text_buf, &mut out);
                out.push(CellSegment::Image { alt, src, width });
                i += consumed;
                continue;
            }
        }

        if decoded[i..].starts_with("![") {
            if let Some((alt, src, consumed)) = parse_inline_markdown_image(&decoded[i..]) {
                flush_text(&mut text_buf, &mut out);
                out.push(CellSegment::Image {
                    alt,
                    src,
                    width: None,
                });
                i += consumed;
                continue;
            }
        }

        if bytes[i] == b'<'
            && decoded
                .get(i..i + 4)
                .is_some_and(|p| p.eq_ignore_ascii_case("<img"))
        {
            if let Some((alt, src, width, consumed)) = parse_inline_html_image(&decoded[i..]) {
                flush_text(&mut text_buf, &mut out);
                out.push(CellSegment::Image { alt, src, width });
                i += consumed;
                continue;
            }
        }

        let ch = decoded[i..].chars().next().expect("valid utf-8 char");
        text_buf.push(ch);
        i += ch.len_utf8();
    }

    flush_text(&mut text_buf, &mut out);
    if out.is_empty() {
        out.push(CellSegment::Text(String::new()));
    }
    out
}

fn parse_inline_wiki_image(rest: &str) -> Option<(String, String, Option<String>, usize)> {
    let close = rest.find("]]")?;
    let end = close + 2;
    let slice = &rest[..end];
    let (alt, src, width) = crate::ui::editor_images::wiki(slice)?;
    Some((alt, src, width, end))
}

fn parse_inline_html_image(rest: &str) -> Option<(String, String, Option<String>, usize)> {
    let bytes = rest.as_bytes();
    let mut quote: Option<u8> = None;
    let mut close = None;
    for (idx, &b) in bytes.iter().enumerate() {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            close = Some(idx + 1);
            break;
        }
    }
    let end = close?;
    let (alt, src, width) = crate::ui::editor_images::html(&rest[..end])?;
    Some((alt, src, width, end))
}

fn parse_inline_markdown_image(rest: &str) -> Option<(String, String, usize)> {
    let after_bang = rest.strip_prefix("![")?;
    let mut alt_end = None;
    let mut escaped = false;
    for (idx, ch) in after_bang.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == ']' {
            alt_end = Some(idx);
            break;
        }
        if ch == '\n' {
            return None;
        }
    }
    let alt_end = alt_end?;
    let after_bracket = &after_bang[alt_end + 1..];
    let dest_area = after_bracket.strip_prefix('(')?;

    let (src, close_rel) = if let Some(angle_rest) = dest_area.trim_start().strip_prefix('<') {
        let lead_ws = dest_area.len() - dest_area.trim_start().len();
        let close_angle = angle_rest.find('>')?;
        let target = angle_rest[..close_angle].trim();
        let after_angle = &angle_rest[close_angle + 1..];
        let close_paren = after_angle.find(')')?;
        let title_part = after_angle[..close_paren].trim();
        if !title_part.is_empty() {
            let valid_title = (title_part.starts_with('"') && title_part.ends_with('"'))
                || (title_part.starts_with('\'') && title_part.ends_with('\''))
                || (title_part.starts_with('(') && title_part.ends_with(')'));
            if !valid_title {
                return None;
            }
        }
        let close_rel = lead_ws + 1 + close_angle + 1 + close_paren;
        (target, close_rel)
    } else {
        let mut depth = 0usize;
        let mut close_paren = None;
        for (idx, ch) in dest_area.char_indices() {
            match ch {
                '\n' => return None,
                '(' => depth += 1,
                ')' => {
                    if depth == 0 {
                        close_paren = Some(idx);
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
        let close_paren = close_paren?;
        let inner = dest_area[..close_paren].trim();
        let target = inner.split_whitespace().next().unwrap_or("");
        (target, close_paren)
    };

    if src.is_empty() {
        return None;
    }
    let alt = after_bang[..alt_end].to_owned();
    let consumed = 2 + alt_end + 2 + close_rel + 1;
    Some((alt, src.to_owned(), consumed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_markdown_html_and_wiki_images_with_text() {
        let segs = split_cell_segments(
            "图1 ![示意](./assets/a.png) 中间 <img src=\"./assets/b.webp\" width=\"120\"> 尾 ![[./assets/c.jpg|80]]",
        );
        assert_eq!(
            segs,
            vec![
                CellSegment::Text("图1".into()),
                CellSegment::Image {
                    alt: "示意".into(),
                    src: "./assets/a.png".into(),
                    width: None,
                },
                CellSegment::Text("中间".into()),
                CellSegment::Image {
                    alt: String::new(),
                    src: "./assets/b.webp".into(),
                    width: Some("120".into()),
                },
                CellSegment::Text("尾".into()),
                CellSegment::Image {
                    alt: String::new(),
                    src: "./assets/c.jpg".into(),
                    width: Some("80".into()),
                },
            ]
        );
    }

    #[test]
    fn ignores_image_syntax_inside_inline_code() {
        let segs = split_cell_segments("示例 `![alt](./assets/a.png)` 与普通文本");
        assert_eq!(
            segs,
            vec![CellSegment::Text(
                "示例 `![alt](./assets/a.png)` 与普通文本".into()
            )]
        );
    }

    #[test]
    fn supports_angle_bracket_image_paths_with_spaces() {
        let segs = split_cell_segments("![截图](<./assets/my shot.png> \"标题\")");
        assert_eq!(
            segs,
            vec![CellSegment::Image {
                alt: "截图".into(),
                src: "./assets/my shot.png".into(),
                width: None,
            }]
        );
    }
}

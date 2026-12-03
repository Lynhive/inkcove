//! 读取拖入文本文档与插入本地文件链接的辅助函数。

use std::{
    fs,
    io::Read,
    ops::Range,
    path::{Path, PathBuf},
};

use anyhow::{bail, ensure, Context, Result};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};

const MAX_CONTENT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_REFERENCE_DEFINITION_ROUNDS: usize = 8;

/// File types that can be read as plain text for document insertion.
pub fn supports_content(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        [
            "md", "markdown", "mc", "txt", "text", "csv", "tsv", "json", "log", "html", "htm",
            "xml", "yaml", "yml", "rs", "js", "ts", "css", "toml",
        ]
        .iter()
        .any(|supported| extension.eq_ignore_ascii_case(supported))
    })
}

/// Read supported text from a regular file, accepting UTF-8 and BOM-marked UTF-16.
pub fn read_content(path: &Path) -> Result<String> {
    let path_metadata = fs::symlink_metadata(path)
        .with_context(|| format!("无法访问来源文件：{}", path.display()))?;
    ensure!(
        path_metadata.is_file() && !path_metadata.file_type().is_symlink(),
        "来源必须是普通文件"
    );
    ensure!(supports_content(path), "不支持的文本文件类型");
    ensure!(
        path_metadata.len() <= MAX_CONTENT_BYTES,
        "文件超过 8 MiB，无法插入"
    );

    let file =
        fs::File::open(path).with_context(|| format!("无法读取来源文件：{}", path.display()))?;
    let opened_path_metadata = fs::symlink_metadata(path)
        .with_context(|| format!("无法访问来源文件：{}", path.display()))?;
    ensure!(
        opened_path_metadata.is_file() && !opened_path_metadata.file_type().is_symlink(),
        "来源必须是普通文件"
    );
    let opened_metadata = file.metadata().context("无法检查来源文件")?;
    ensure!(opened_metadata.is_file(), "来源必须是普通文件");
    ensure!(
        opened_metadata.len() <= MAX_CONTENT_BYTES,
        "文件超过 8 MiB，无法插入"
    );
    let mut bytes = Vec::with_capacity(opened_metadata.len() as usize);
    file.take(MAX_CONTENT_BYTES + 1)
        .read_to_end(&mut bytes)
        .context("无法读取来源文件")?;
    ensure!(
        bytes.len() as u64 <= MAX_CONTENT_BYTES,
        "文件超过 8 MiB，无法插入"
    );

    let content = decode_text(&bytes)?;
    ensure!(!content.contains('\0'), "文件含 NUL，无法作为文本插入");
    ensure!(
        !content.chars().any(|character| {
            character.is_control() && !matches!(character, '\n' | '\r' | '\t' | '\u{000C}')
        }),
        "文件含二进制控制字符，无法作为文本插入"
    );
    Ok(content)
}

fn decode_text(bytes: &[u8]) -> Result<String> {
    if let Some(bytes) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8(bytes.to_vec()).context("文件不是有效的 UTF-8 文本");
    }

    if let Some(bytes) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(bytes, true);
    }
    if let Some(bytes) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(bytes, false);
    }

    String::from_utf8(bytes.to_vec()).context("文件不是有效的 UTF-8 文本")
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> Result<String> {
    ensure!(bytes.len().is_multiple_of(2), "UTF-16 文件长度无效");
    let units = bytes.chunks_exact(2).map(|pair| {
        let pair = [pair[0], pair[1]];
        if little_endian {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        }
    });
    let mut content = String::new();
    for character in char::decode_utf16(units) {
        content.push(character.context("UTF-16 文件含无效字符")?);
    }
    Ok(content)
}

/// Make an absolute local `file:` URL, with path characters escaped for Markdown.
pub fn file_link(path: &Path) -> Result<String> {
    ensure!(path.is_absolute(), "文件链接路径必须是绝对路径");
    ensure!(path.is_file(), "文件链接目标必须是文件");
    let absolute = path
        .canonicalize()
        .with_context(|| format!("无法解析文件路径：{}", path.display()))?;
    let url = url::Url::from_file_path(&absolute)
        .map_err(|_| anyhow::anyhow!("无法将路径转换为本地文件 URL：{}", path.display()))?;
    // Parentheses are valid URL path characters but are also Markdown link delimiters.
    Ok(url.as_str().replace('(', "%28").replace(')', "%29"))
}

/// Convert a local `file:` URL back to an absolute path, ignoring query and fragment suffixes.
pub fn local_file_path(value: &str) -> Result<PathBuf> {
    let mut url = url::Url::parse(value).context("无效的本地文件 URL")?;
    ensure!(url.scheme() == "file", "只接受 file URL");
    ensure!(
        url.username().is_empty() && url.password().is_none() && url.port().is_none(),
        "file URL 不应包含凭据或端口"
    );
    #[cfg(not(windows))]
    ensure!(
        url.host_str().is_none() || url.host_str() == Some("localhost"),
        "file URL 必须指向本机"
    );
    url.set_query(None);
    url.set_fragment(None);
    let path = url
        .to_file_path()
        .map_err(|_| anyhow::anyhow!("file URL 不能转换为本地路径"))?;
    ensure!(path.is_absolute(), "file URL 必须指向绝对路径");
    Ok(path)
}

/// Read a dropped document and make its existing relative Markdown links portable.
/// Relative references are resolved from the source document's directory.
pub fn content_for_insertion(source: &Path, _destination_note: &Path) -> Result<String> {
    let content = read_content(source)?;
    if !is_markdown(source) {
        return Ok(content);
    }

    let source = source
        .canonicalize()
        .with_context(|| format!("无法解析来源文档：{}", source.display()))?;
    let base = source.parent().context("来源文档没有父目录")?;
    rewrite_local_references(&content, base)
}

fn is_markdown(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("md")
            || extension.eq_ignore_ascii_case("markdown")
            || extension.eq_ignore_ascii_case("mc")
    })
}

fn rewrite_local_references(content: &str, base: &Path) -> Result<String> {
    let parser = Parser::new_ext(content, Options::all());
    let definition_spans = collect_reference_definition_spans(content, &parser)?;
    let mut edits = Vec::new();

    for span in definition_spans {
        let preserved_newlines = content[span.clone()]
            .chars()
            .filter(|character| matches!(character, '\r' | '\n'))
            .collect();
        edits.push((span, preserved_newlines));
    }

    for (event, span) in parser.into_offset_iter() {
        if let Event::Start(
            Tag::Image {
                link_type,
                dest_url,
                title,
                ..
            }
            | Tag::Link {
                link_type,
                dest_url,
                title,
                ..
            },
        ) = event
        {
            let raw = &content[span.clone()];
            match link_type {
                LinkType::Inline => {
                    if let (Some(range), Some(replacement)) = (
                        inline_destination(raw),
                        local_file_url(dest_url.as_ref(), base),
                    ) {
                        edits.push((
                            range.start + span.start..range.end + span.start,
                            replacement,
                        ));
                    }
                }
                LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut => {
                    if let Some(suffix) = reference_suffix_range(content, span.clone(), link_type) {
                        let destination = resolved_reference_url(dest_url.as_ref(), base);
                        let title = inline_title_suffix(title.as_ref());
                        edits.push((suffix, format!("(<{destination}>{title})")));
                    }
                }
                LinkType::WikiLink { .. } => {
                    let range = raw.find("[[").map(|start| {
                        let start = start + 2;
                        let end = raw[start..]
                            .find(['|', ']'])
                            .map_or(raw.len(), |offset| start + offset);
                        start..end
                    });
                    if let (Some(range), Some(replacement)) =
                        (range, local_file_url(dest_url.as_ref(), base))
                    {
                        edits.push((
                            range.start + span.start..range.end + span.start,
                            replacement,
                        ));
                    }
                }
                _ => {}
            }
        }
    }

    edits.sort_by_key(|(range, _)| range.start);
    edits.dedup_by(|left, right| left.0 == right.0);

    let mut result = content.to_owned();
    for (range, url) in edits.into_iter().rev() {
        result.replace_range(range, &url);
    }
    Ok(result)
}

fn collect_reference_definition_spans(
    content: &str,
    first_parser: &Parser<'_>,
) -> Result<Vec<Range<usize>>> {
    let mut spans = parser_definition_spans(first_parser);
    if spans.is_empty() {
        return Ok(spans);
    }

    let mut masked = content.to_owned();
    mask_definition_spans(&mut masked, content, &spans)?;
    for round in 2..=MAX_REFERENCE_DEFINITION_ROUNDS {
        let parser = Parser::new_ext(&masked, Options::all());
        let next = parser_definition_spans(&parser);
        if next.is_empty() {
            return Ok(spans);
        }
        if round == MAX_REFERENCE_DEFINITION_ROUNDS {
            bail!("文档包含过多重复引用定义，无法插入内容");
        }
        mask_definition_spans(&mut masked, content, &next)?;
        spans.extend(next);
    }
    unreachable!("引用定义轮次循环总会返回或报错")
}

fn parser_definition_spans(parser: &Parser<'_>) -> Vec<Range<usize>> {
    let mut spans = parser
        .reference_definitions()
        .iter()
        .map(|(_, definition)| definition.span.clone())
        .collect::<Vec<_>>();
    spans.sort_by_key(|span| span.start);
    spans.dedup();
    spans
}

fn mask_definition_spans(
    masked: &mut String,
    original: &str,
    spans: &[Range<usize>],
) -> Result<()> {
    ensure!(masked.len() == original.len(), "Markdown 屏蔽副本长度无效");
    let original_bytes = original.as_bytes();
    let mut bytes = masked.as_bytes().to_vec();
    for span in spans {
        let source = original_bytes
            .get(span.clone())
            .context("Markdown 引用定义范围无效")?;
        let target = bytes
            .get_mut(span.clone())
            .context("Markdown 屏蔽副本范围无效")?;
        ensure!(
            target.len() == source.len(),
            "Markdown 引用定义屏蔽长度无效"
        );
        for (target, source) in target.iter_mut().zip(source) {
            *target = if matches!(*source, b'\r' | b'\n') {
                *source
            } else {
                b' '
            };
        }
    }
    *masked = String::from_utf8(bytes).context("Markdown 屏蔽副本不是有效 UTF-8")?;
    Ok(())
}

fn reference_suffix_range(
    content: &str,
    span: Range<usize>,
    link_type: LinkType,
) -> Option<Range<usize>> {
    let raw = content.get(span.clone())?;
    let bytes = raw.as_bytes();
    match link_type {
        LinkType::Shortcut => Some(span.end..span.end),
        LinkType::Collapsed => {
            let end = if raw.ends_with("[]") {
                span.end
            // pulldown-cmark 0.13 的 collapsed 事件范围可能只含显示标签，
            // 空引用标签仍紧邻在事件之后，需要一起替换。
            } else if content.get(span.end..span.end.checked_add(2)?) == Some("[]") {
                span.end + 2
            } else {
                return None;
            };
            Some(end - 2..end)
        }
        LinkType::Reference => {
            if bytes.last() != Some(&b']') {
                return None;
            }
            let mut index = bytes.len() - 1;
            while index > 0 {
                index -= 1;
                if bytes[index] == b'[' {
                    let mut backslashes = 0;
                    let mut previous = index;
                    while previous > 0 && bytes[previous - 1] == b'\\' {
                        backslashes += 1;
                        previous -= 1;
                    }
                    if backslashes % 2 == 0 {
                        let mut start = index;
                        while start > 0 && bytes[start - 1].is_ascii_whitespace() {
                            start -= 1;
                        }
                        return Some(span.start + start..span.end);
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn local_file_url(value: &str, base: &Path) -> Option<String> {
    if value.is_empty() || value.starts_with('#') || value.starts_with("//") {
        return None;
    }
    let split = value.find(['?', '#']).unwrap_or(value.len());
    let (path_part, suffix) = value.split_at(split);
    if path_part.is_empty()
        || path_part.starts_with('/')
        || path_part.starts_with("\\\\")
        || path_part.to_ascii_lowercase().starts_with("file:")
        || (is_uri_scheme(path_part) && !is_windows_drive_path(path_part))
    {
        return None;
    }

    let path = PathBuf::from(crate::paths::to_forward_slashes(&decode_url_path(
        path_part,
    )?));
    if path.is_absolute() {
        return None;
    }
    let resolved = base.join(path).canonicalize().ok()?;
    if !resolved.is_file() {
        return None;
    }
    Some(format!("{}{suffix}", file_link(&resolved).ok()?))
}

fn resolved_reference_url(value: &str, base: &Path) -> String {
    if value.is_empty() {
        return String::new();
    }
    if let Some(url) = local_file_url(value, base) {
        return url;
    }

    let split = value.find(['?', '#']).unwrap_or(value.len());
    let (path_part, suffix) = value.split_at(split);
    if path_part.is_empty()
        || path_part.starts_with("//")
        || path_part.to_ascii_lowercase().starts_with("file:")
        || (is_uri_scheme(path_part) && !is_windows_drive_path(path_part))
    {
        return value.to_owned();
    }

    let Some(decoded) = decode_url_path(path_part) else {
        return value.to_owned();
    };
    let path = PathBuf::from(crate::paths::to_forward_slashes(&decoded));
    let absolute = if path.is_absolute() {
        path
    } else {
        base.join(path)
    };
    let url = if absolute.is_file() {
        absolute
            .canonicalize()
            .ok()
            .and_then(|path| file_link(&path).ok())
    } else {
        file_url_for_path(&absolute)
    };
    url.map(|url| format!("{url}{suffix}"))
        .unwrap_or_else(|| value.to_owned())
}

#[cfg(windows)]
fn is_windows_drive_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

#[cfg(not(windows))]
fn is_windows_drive_path(_value: &str) -> bool {
    false
}

fn file_url_for_path(path: &Path) -> Option<String> {
    url::Url::from_file_path(path)
        .ok()
        .map(|url| url.as_str().replace('(', "%28").replace(')', "%29"))
}

fn inline_title_suffix(title: &str) -> String {
    if title.is_empty() {
        return String::new();
    }
    let mut escaped = String::with_capacity(title.len());
    for character in title.chars() {
        if matches!(character, '\\' | '"') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    format!(" \"{escaped}\"")
}

fn is_uri_scheme(value: &str) -> bool {
    let Some((scheme, _)) = value.split_once(':') else {
        return false;
    };
    let mut characters = scheme.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '.' | '-')
        })
}

fn decode_url_path(value: &str) -> Option<String> {
    let mut decoded = Vec::with_capacity(value.len());
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (
                (bytes[index + 1] as char).to_digit(16),
                (bytes[index + 2] as char).to_digit(16),
            ) {
                decoded.push((high * 16 + low) as u8);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(decoded).ok()
}

fn inline_destination(raw: &str) -> Option<Range<usize>> {
    let bytes = raw.as_bytes();
    let mut depth = 0;
    let mut index = usize::from(bytes.first() == Some(&b'!'));
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => {
                index += 2;
                continue;
            }
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 && bytes.get(index + 1) == Some(&b'(') {
                    return destination_range(raw, index + 2);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn destination_range(raw: &str, mut start: usize) -> Option<Range<usize>> {
    let bytes = raw.as_bytes();
    while bytes.get(start).is_some_and(u8::is_ascii_whitespace) {
        start += 1;
    }
    let angle = bytes.get(start) == Some(&b'<');
    if angle {
        start += 1;
    }
    let mut end = start;
    let mut depth = 0;
    while end < bytes.len() {
        match bytes[end] {
            b'\\' => {
                end += 2;
                continue;
            }
            b'>' if angle => break,
            b'(' if !angle => depth += 1,
            b')' if !angle && depth == 0 => break,
            b')' if !angle => depth -= 1,
            byte if !angle && byte.is_ascii_whitespace() => break,
            _ => {}
        }
        end += 1;
    }
    (end > start && end <= raw.len()).then_some(start..end)
}

/// Escape a label for use inside a Markdown link's `[...]` section.
pub fn markdown_label(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    let mut characters = value.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '[' => escaped.push_str("\\["),
            ']' => escaped.push_str("\\]"),
            '\r' => {
                escaped.push_str("\\n");
                if characters.peek() == Some(&'\n') {
                    characters.next();
                }
            }
            '\n' | '\u{0085}' | '\u{2028}' | '\u{2029}' => escaped.push_str("\\n"),
            _ => escaped.push(character),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Fixture(crate::test_support::TempWorkspace);

    impl Fixture {
        fn new() -> Self {
            Self(crate::test_support::TempWorkspace::new(
                "mochi-document-insert-",
            ))
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    #[test]
    fn reads_supported_utf8_without_modifying_the_source() {
        let fixture = Fixture::new();
        let path = fixture.path("计划 草稿#1.md");
        let original = "# 日记\nHello\n".as_bytes();
        fs::write(&path, original).unwrap();

        assert!(supports_content(&path));
        assert_eq!(read_content(&path).unwrap(), "# 日记\nHello\n");
        assert_eq!(read_content(&path).unwrap(), "# 日记\nHello\n");
        assert_eq!(fs::read(path).unwrap(), original);
    }

    #[test]
    fn strips_utf8_bom() {
        let fixture = Fixture::new();
        let path = fixture.path("bom.txt");
        fs::write(&path, b"\xEF\xBB\xBFplain text").unwrap();

        assert_eq!(read_content(&path).unwrap(), "plain text");
    }

    #[test]
    fn file_links_escape_url_and_markdown_delimiters() {
        let fixture = Fixture::new();
        #[cfg(not(windows))]
        let path = fixture.path("目录 #问? 100% (草稿).md");
        #[cfg(windows)]
        let path = fixture.path("目录 #问 100% (草稿).md");
        fs::write(&path, "body").unwrap();

        let link = file_link(&path).unwrap();
        assert!(link.starts_with("file:///"));
        assert!(link.contains("%20"));
        assert!(link.contains("%23"));
        #[cfg(not(windows))]
        assert!(link.contains("%3F"));
        assert!(link.contains("%25"));
        assert!(link.contains("%28"));
        assert!(link.contains("%29"));
        assert!(link.contains("%E7%9B%AE%E5%BD%95"));
        assert!(!link.contains(' '));
        assert!(!link.contains('#'));
        assert!(!link.contains('?'));
        assert!(file_link(std::path::Path::new("relative.md")).is_err());
        assert_eq!(
            local_file_path(&format!("{link}?view=1#section"))
                .unwrap()
                .canonicalize()
                .unwrap(),
            path.canonicalize().unwrap()
        );
        assert!(local_file_path("https://example.invalid/a").is_err());

        assert_eq!(
            markdown_label("[草稿]\\副本\r\n第二行"),
            "\\[草稿\\]\\\\副本\\n第二行"
        );
    }

    #[cfg(windows)]
    #[test]
    fn local_file_path_supports_windows_drive_and_unc_urls() {
        let drive =
            local_file_path("file:///C:/A%20B%23%3F%25%28%29%E7%9B%AE%E5%BD%95.md?view=1#section")
                .unwrap();
        assert_eq!(drive, PathBuf::from(r"C:\A B#?%()目录.md"));

        let unc = local_file_path("file://server/share/a%20b.png").unwrap();
        assert_eq!(unc, PathBuf::from(r"\\server\share\a b.png"));
    }

    #[test]
    fn insertion_rewrites_local_markdown_targets_and_keeps_suffixes() {
        let fixture = Fixture::new();
        let source = fixture.path("source.mc");
        let destination_note = fixture.path("destination.md");
        let image = fixture.path("图片 #1.png");
        let attachment = fixture.path("附件 (草稿).pdf");
        fs::write(&image, b"image").unwrap();
        fs::write(&attachment, b"attachment").unwrap();
        let original = concat!(
            "[Reference]:\n",
            "  <./图片%20%231.png?source=ref#part>\n",
            "  \"Reference\n",
            "    title\"\n",
            "\n",
            "[Escaped\\]:Reference]:\n",
            "  <./图片%20%231.png?source=escaped#part>\n",
            "  'Escaped\n",
            "    label'\n",
            "\n",
            "![Ref][Reference]\n\n",
            "![Reference][]\n\n",
            "![Reference]\n\n",
            "![Escaped][Escaped\\]:Reference]\n\n",
            "[Doc][Reference]\n\n",
            "[Reference][]\n\n",
            "[Reference]\n\n",
            "[a `[`][Reference]\n\n",
            "[![nested](./图片%20%231.png?inner=1)][Reference]\n\n",
            "\n",
            "![图](./图片%20%231.png?raw=1#view)\n\n",
            "[PDF](<./附件%20%28草稿%29.pdf#page=2>)\n\n",
            "[Web](https://example.invalid/picture.png)\n\n",
            "```md\n[Literal]: <./missing.png>\n![example](./missing.png)\n```\n",
            "[Invalid]: <unterminated\n",
        );
        fs::write(&source, original).unwrap();

        assert!(supports_content(&source));
        assert_eq!(
            Parser::new_ext(original, Options::all())
                .reference_definitions()
                .iter()
                .count(),
            2
        );
        let result = content_for_insertion(&source, &destination_note).unwrap();
        let image_url = file_link(&image).unwrap();
        let attachment_url = file_link(&attachment).unwrap();
        assert!(!result.contains("[Reference]:"));
        assert!(!result.contains("[Escaped\\]:Reference]:"));
        assert!(!result.contains("[Reference][]"));
        assert!(result.contains(&format!("![Ref](<{image_url}?source=ref#part>")));
        assert!(result.contains(&format!("![Escaped](<{image_url}?source=escaped#part>")));
        assert!(result.contains(&format!("[Doc](<{image_url}?source=ref#part>")));
        assert!(result.contains(&format!("[a `[`](<{image_url}?source=ref#part>")));
        assert!(result.contains(&format!(
            "[![nested]({image_url}?inner=1)](<{image_url}?source=ref#part>"
        )));
        assert!(result.contains(&format!("![图]({image_url}?raw=1#view)")));
        assert!(result.contains(&format!("[PDF](<{attachment_url}#page=2>)")));
        assert!(result.contains("[Web](https://example.invalid/picture.png)"));
        assert!(result.contains("[Literal]: <./missing.png>"));
        assert!(result.contains("[Invalid]: <unterminated"));
        assert!(result.contains("![example](./missing.png)"));

        let collect_links = |markdown: &str| {
            Parser::new_ext(markdown, Options::all())
                .into_offset_iter()
                .filter_map(|(event, _)| match event {
                    Event::Start(Tag::Image {
                        link_type,
                        dest_url,
                        title,
                        ..
                    }) => Some((true, link_type, dest_url.to_string(), title.to_string())),
                    Event::Start(Tag::Link {
                        link_type,
                        dest_url,
                        title,
                        ..
                    }) => Some((false, link_type, dest_url.to_string(), title.to_string())),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let original_links = collect_links(original);
        assert!(original_links.iter().any(|link| {
            link.0 && link.1 == LinkType::Reference && link.2.ends_with("?source=escaped#part")
        }));
        assert_eq!(original_links.len(), 13);
        let parsed_links = collect_links(&result);
        assert_eq!(
            parsed_links.len(),
            13,
            "original={original_links:#?}; parsed={parsed_links:#?}; result={result}"
        );
        assert_eq!(
            original_links.iter().map(|link| link.1).collect::<Vec<_>>(),
            vec![
                LinkType::Reference,
                LinkType::Collapsed,
                LinkType::Shortcut,
                LinkType::Reference,
                LinkType::Reference,
                LinkType::Collapsed,
                LinkType::Shortcut,
                LinkType::Reference,
                LinkType::Reference,
                LinkType::Inline,
                LinkType::Inline,
                LinkType::Inline,
                LinkType::Inline,
            ]
        );
        assert_eq!(
            parsed_links.iter().map(|link| link.1).collect::<Vec<_>>(),
            vec![LinkType::Inline; 13]
        );
        let reference_title = "Reference\ntitle".to_owned();
        let escaped_title = "Escaped\nlabel".to_owned();
        assert_eq!(
            parsed_links.iter().map(|link| &link.3).collect::<Vec<_>>(),
            vec![
                &reference_title,
                &reference_title,
                &reference_title,
                &escaped_title,
                &reference_title,
                &reference_title,
                &reference_title,
                &reference_title,
                &reference_title,
                &String::new(),
                &String::new(),
                &String::new(),
                &String::new(),
            ]
        );
        let image_url = file_link(&image).unwrap();
        let attachment_url = file_link(&attachment).unwrap();
        assert_eq!(
            parsed_links
                .iter()
                .map(|link| link.2.as_str())
                .collect::<Vec<_>>(),
            vec![
                format!("{image_url}?source=ref#part"),
                format!("{image_url}?source=ref#part"),
                format!("{image_url}?source=ref#part"),
                format!("{image_url}?source=escaped#part"),
                format!("{image_url}?source=ref#part"),
                format!("{image_url}?source=ref#part"),
                format!("{image_url}?source=ref#part"),
                format!("{image_url}?source=ref#part"),
                format!("{image_url}?source=ref#part"),
                format!("{image_url}?inner=1"),
                format!("{image_url}?raw=1#view"),
                format!("{attachment_url}#page=2"),
                "https://example.invalid/picture.png".to_owned(),
            ]
        );
        let image_paths = parsed_links
            .iter()
            .filter(|link| link.0)
            .map(|link| local_file_path(&link.2).unwrap().canonicalize().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(image_paths.len(), 6);
        assert!(image_paths
            .iter()
            .all(|path| path == &image.canonicalize().unwrap()));
        assert_eq!(fs::read_to_string(&source).unwrap(), original);
    }

    #[test]
    fn removes_all_same_label_reference_definitions_from_one_source() {
        let fixture = Fixture::new();
        let source = fixture.path("duplicates.md");
        let first = fixture.path("first.png");
        let second = fixture.path("second.png");
        let third = fixture.path("third.png");
        fs::write(&first, b"first").unwrap();
        fs::write(&second, b"second").unwrap();
        fs::write(&third, b"third").unwrap();
        let original = concat!(
            "[same]: <./first.png>\n\n",
            "[same]: <./second.png>\n\n",
            "[same]: <./third.png>\n\n",
            "![Same][same]\n",
        );
        fs::write(&source, original).unwrap();

        assert_eq!(
            Parser::new_ext(original, Options::all())
                .reference_definitions()
                .iter()
                .count(),
            1
        );
        let result = content_for_insertion(&source, &fixture.path("destination.md")).unwrap();
        let expected = file_link(&first).unwrap();
        assert!(!result.contains("[same]:"));
        assert!(result.contains(&format!("![Same](<{expected}>)")));
        let image_destinations = Parser::new_ext(&result, Options::all())
            .into_offset_iter()
            .filter_map(|(event, _)| match event {
                Event::Start(Tag::Image { dest_url, .. }) => Some(dest_url.to_string()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(image_destinations, vec![expected]);
        assert_eq!(fs::read_to_string(&source).unwrap(), original);
    }

    #[test]
    fn errors_when_reference_definition_collection_exceeds_eight_rounds() {
        let fixture = Fixture::new();
        let source = fixture.path("too-many-definitions.md");
        let mut original = String::new();
        for index in 0..8 {
            original.push_str(&format!("[same]: <./asset-{index}.png>\n\n"));
        }
        original.push_str("![Same][same]\n");
        fs::write(&source, &original).unwrap();

        let error = content_for_insertion(&source, &fixture.path("destination.md")).unwrap_err();
        assert!(error.to_string().contains("重复引用定义"));
        assert_eq!(fs::read_to_string(&source).unwrap(), original);
    }

    #[test]
    fn decodes_bom_marked_utf16_little_and_big_endian() {
        let fixture = Fixture::new();
        let content = "标题\nBody 😀";
        let units = content.encode_utf16().collect::<Vec<_>>();

        let little_endian = fixture.path("little.txt");
        let mut bytes = vec![0xFF, 0xFE];
        for unit in &units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        fs::write(&little_endian, bytes).unwrap();
        assert_eq!(read_content(&little_endian).unwrap(), content);

        let big_endian = fixture.path("big.txt");
        let mut bytes = vec![0xFE, 0xFF];
        for unit in &units {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        fs::write(&big_endian, bytes).unwrap();
        assert_eq!(read_content(&big_endian).unwrap(), content);
    }

    #[test]
    fn rejects_binary_nul_and_oversized_files() {
        let fixture = Fixture::new();
        let nul = fixture.path("nul.txt");
        fs::write(&nul, b"text\0data").unwrap();
        assert!(read_content(&nul).is_err());

        let binary = fixture.path("binary.txt");
        fs::write(&binary, [0x80, 0x81]).unwrap();
        assert!(read_content(&binary).is_err());

        let oversized = fixture.path("large.txt");
        fs::write(&oversized, vec![b'a'; MAX_CONTENT_BYTES as usize + 1]).unwrap();
        assert!(read_content(&oversized).is_err());
    }
}

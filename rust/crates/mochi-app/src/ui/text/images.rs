//! Inline `<img ...>` tag parsing with exact source bounds.
use super::InlineImage;
use crate::ui::{containers, editor_images, styles};

fn style_property(tag: &str, name: &str) -> Option<String> {
    let style = containers::attribute(tag, "style")?;
    style.split(';').find_map(|decl| {
        let (key, value) = decl.split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim().to_owned())
            .filter(|v| !v.is_empty())
    })
}

/// Parse an `<img ...>` tag at the start of `source`, returning its exact byte range `0..end`.
pub(in crate::ui) fn html(source: &str) -> Option<InlineImage> {
    if !source
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case("<img"))
    {
        return None;
    }
    if !source[4..].chars().next().is_some_and(char::is_whitespace) {
        return None;
    }
    let end = styles::html_tag_length(source)?;
    let tag = &source[..end];
    let src = containers::attribute(tag, "src")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())?;
    let alt = containers::attribute(tag, "alt").unwrap_or_default();
    let width = containers::attribute(tag, "width")
        .or_else(|| style_property(tag, "width"))
        .filter(|w| editor_images::parse_width(w, 100.0).is_some());
    let height = containers::attribute(tag, "height")
        .or_else(|| style_property(tag, "height"))
        .filter(|h| editor_images::parse_width(h, 100.0).is_some());
    Some(InlineImage {
        source: 0..end,
        alt,
        src,
        width,
        height,
        target: None,
    })
}

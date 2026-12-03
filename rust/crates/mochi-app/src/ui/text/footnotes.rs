//! Footnote spellings are recognized without changing their UTF-8 source range.
use std::ops::Range;

/// Return the identifier and complete byte length of an inline `[^identifier]`.
pub(in crate::ui) fn reference(source: &str) -> Option<(&str, usize)> {
    let body = source.strip_prefix("[^")?;
    for (close, ch) in body.char_indices() {
        if ch == ']' {
            return (close > 0).then_some((&body[..close], close + 3));
        }
        if ch == '[' || ch.is_whitespace() {
            return None;
        }
    }
    None
}

/// A definition may have up to three leading spaces. Its body starts after the
/// colon and horizontal separator, so repeated identifiers never confuse mapping.
pub(in crate::ui) fn definition(source: &str) -> Option<(&str, usize)> {
    let indent = source.bytes().take_while(|&byte| byte == b' ').count();
    if indent > 3 {
        return None;
    }
    let (label, length) = reference(&source[indent..])?;
    let after = indent + length;
    let tail = source.get(after..)?.strip_prefix(':')?;
    let separator = tail
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    Some((label, after + 1 + separator))
}

/// The displayed identifier owns only its original bytes, excluding `[^`, `]:`
/// and the separator before the independently editable body.
pub(in crate::ui) fn definition_label_range(source: &str) -> Option<Range<usize>> {
    let (label, _) = definition(source)?;
    let start = source.bytes().take_while(|&byte| byte == b' ').count() + 2;
    Some(start..start + label.len())
}

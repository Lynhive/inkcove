//! 按字符数或字节数截断 UTF-8 文本，保留完整字符。

/// 按 Unicode 标量（`char`）数量安全截断切片，绝不在多字节字符中间切开。
pub fn truncate_chars(text: &str, max_chars: usize) -> &str {
    match text.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => &text[..byte_idx],
        None => text,
    }
}

/// 取最后 `max_chars` 个 Unicode 标量（`char`），返回原文切片。
pub fn take_tail_chars(text: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    text.char_indices()
        .rev()
        .nth(max_chars - 1)
        .map_or(text, |(byte_idx, _)| &text[byte_idx..])
}

/// 按最大字节数向前回退到合法 UTF-8 字符边界截断。
pub fn truncate_bytes_boundary(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// 超过 `max_chars` 个字符时截断并追加 `ellipsis`（如 `"…"` 或 `"..."`）。
pub fn truncate_with_ellipsis(text: &str, max_chars: usize, ellipsis: &str) -> String {
    match text.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => format!("{}{ellipsis}", &text[..byte_idx]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_cjk_and_emoji_safely_on_boundaries() {
        let s = "墨池😀笔记工作台";
        assert_eq!(truncate_chars(s, 3), "墨池😀");
        assert_eq!(truncate_with_ellipsis(s, 3, "…"), "墨池😀…");
        assert_eq!(truncate_with_ellipsis("短", 5, "…"), "短");
        assert_eq!(truncate_bytes_boundary(s, 7), "墨池");
    }
}

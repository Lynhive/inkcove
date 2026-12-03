//! 统一的十六进制 RGB 颜色解析与格式化（消除全仓 17 处散落的 `from_str_radix(_, 16)`）。

/// 解析 `#RGB`、`RGB`、`#RRGGBB`、`RRGGBB`、`#RRGGBBAA` 或 `RRGGBBAA` 为 `0xRRGGBB`。
pub fn parse_hex_rgb(raw: &str) -> Option<u32> {
    let hex = raw.trim().strip_prefix('#').unwrap_or_else(|| raw.trim());
    if !hex.is_ascii() {
        return None;
    }
    match hex.len() {
        3 => {
            let r = u32::from_str_radix(&hex[0..1], 16).ok()?;
            let g = u32::from_str_radix(&hex[1..2], 16).ok()?;
            let b = u32::from_str_radix(&hex[2..3], 16).ok()?;
            Some(((r * 17) << 16) | ((g * 17) << 8) | (b * 17))
        }
        6 | 8 => u32::from_str_radix(&hex[0..6], 16).ok(),
        _ => None,
    }
}

/// 严格解析 6 位十六进制颜色（允许带或不带前导 `#`），拒绝 3 位缩写与脏输入。
pub fn parse_hex_rgb6(raw: &str) -> Option<u32> {
    let hex = raw.trim().strip_prefix('#').unwrap_or_else(|| raw.trim());
    (hex.len() == 6 && hex.is_ascii())
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

/// 按十六进制整数解析旧颜色字段：去掉所有前导 `#`，不裁空白或扩展缩写。
pub fn parse_hex_u32(raw: &str) -> Option<u32> {
    u32::from_str_radix(raw.trim_start_matches('#'), 16).ok()
}

/// 将 `0xRRGGBB` 格式化为小写 `#rrggbb`。
pub fn format_hex_rgb(rgb: u32) -> String {
    format!("#{:06x}", rgb & 0x00FF_FFFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_short_full_and_alpha_hex_colors() {
        assert_eq!(parse_hex_rgb("#f80"), Some(0xff8800));
        assert_eq!(parse_hex_rgb("abc"), Some(0xaabbcc));
        assert_eq!(parse_hex_rgb("#3B82F6"), Some(0x3b82f6));
        assert_eq!(parse_hex_rgb("1e293bff"), Some(0x1e293b));
        assert_eq!(parse_hex_rgb6("#3B82F6"), Some(0x3b82f6));
        assert_eq!(parse_hex_rgb6("#f80"), None);
        assert_eq!(parse_hex_rgb("zzzzzz"), None);
        assert_eq!(format_hex_rgb(0x013B82F6), "#3b82f6");
    }
}

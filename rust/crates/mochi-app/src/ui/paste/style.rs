use super::*;

pub(super) fn style_for_element(element: &ElementRef<'_>, parent: &InlineStyle) -> InlineStyle {
    let name = element.value().name().to_ascii_lowercase();
    let mut style = parent.clone();
    match name.as_str() {
        "b" | "strong" => style.bold = true,
        "i" | "em" | "cite" | "var" => style.italic = true,
        "s" | "strike" | "del" => style.strike = true,
        "u" => style.underline = true,
        "code" | "kbd" | "samp" => style.code = true,
        "mark" => style.background = Some("#fff2cc".to_owned()),
        _ => {}
    }

    if let Some(style_text) = element.attr("style") {
        apply_css_style(&mut style, style_text);
    }
    if name == "font" {
        if let Some(color) = element
            .attr("color")
            .and_then(parse_color)
            .and_then(sanitize_foreground_color)
        {
            style.color = Some(color);
        }
    }
    if let Some(class) = element.attr("class") {
        for token in class.split_ascii_whitespace() {
            let token = token.to_ascii_lowercase();
            if token.contains("underline") {
                style.underline = true;
            }
            if token.contains("strike") || token.contains("through") {
                style.strike = true;
            }
            if token == "bold" || token == "strong" {
                style.bold = true;
            }
            if token == "italic" || token == "emphasis" {
                style.italic = true;
            }
        }
    }
    style
}

pub(super) fn apply_css_style(style: &mut InlineStyle, declarations: &str) {
    for declaration in declarations.split(';') {
        let Some((raw_name, raw_value)) = declaration.split_once(':') else {
            continue;
        };
        let name = raw_name.trim().to_ascii_lowercase();
        let value = raw_value.trim().trim_end_matches("!important").trim();
        match name.as_str() {
            "color" | "mso-foreground" => {
                if let Some(color) = parse_color(value).and_then(sanitize_foreground_color) {
                    style.color = Some(color);
                }
            }
            "background-color" | "mso-highlight" => {
                if let Some(color) = parse_color(value).and_then(sanitize_background_color) {
                    style.background = Some(color);
                }
            }
            "background" => {
                if let Some(color) = parse_color(value).and_then(sanitize_background_color) {
                    style.background = Some(color);
                }
            }
            "font-weight" | "mso-bidi-font-weight"
                if value.eq_ignore_ascii_case("bold")
                    || value.eq_ignore_ascii_case("bolder")
                    || value
                        .parse::<u16>()
                        .ok()
                        .is_some_and(|weight| weight >= 600) =>
            {
                style.bold = true;
            }
            "font-style"
                if value.eq_ignore_ascii_case("italic")
                    || value.eq_ignore_ascii_case("oblique") =>
            {
                style.italic = true;
            }
            "text-decoration" | "text-decoration-line" => {
                let value = value.to_ascii_lowercase();
                style.underline |= value.contains("underline");
                style.strike |= value.contains("line-through");
            }
            _ => {}
        }
    }
}

pub(super) fn text_alignment(declarations: &str) -> Option<&'static str> {
    declarations.split(';').find_map(|declaration| {
        let (raw_name, raw_value) = declaration.split_once(':')?;
        if !raw_name.trim().eq_ignore_ascii_case("text-align") {
            return None;
        }
        let value = raw_value.trim().to_ascii_lowercase();
        let value = value.strip_suffix("!important").unwrap_or(&value).trim();
        match value {
            "left" => Some("left"),
            "center" => Some("center"),
            "right" => Some("right"),
            _ => None,
        }
    })
}

pub(super) fn parse_color(value: &str) -> Option<String> {
    let value = value
        .trim()
        .trim_end_matches("!important")
        .trim()
        .to_ascii_lowercase();
    if value.is_empty() || value == "transparent" || value.contains("url(") {
        return None;
    }
    if let Some(hex) = value.strip_prefix('#') {
        // 切分字节前先校验完整的词法单元。CSS 输入不可信，一个非 ASCII
        // 字符就能让 `hex[..3]` panic，哪怕它的 UTF-8 字节长度碰巧看着合法。
        if !hex.is_ascii() || !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return None;
        }
        let hex = match hex.len() {
            3 => hex.chars().flat_map(|ch| [ch, ch]).collect::<String>(),
            4 => hex[..3].chars().flat_map(|ch| [ch, ch]).collect::<String>(),
            6 | 8 => hex[..6].to_owned(),
            _ => return None,
        };
        if hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Some(format!("#{hex}"));
        }
        return None;
    }
    if let Some(body) = value
        .strip_prefix("rgb(")
        .and_then(|v| v.strip_suffix(')'))
        .or_else(|| {
            value
                .strip_prefix("rgba(")
                .and_then(|v| v.strip_suffix(')'))
        })
    {
        let components = body
            .replace([',', '/'], " ")
            .split_whitespace()
            .take(3)
            .map(parse_color_component)
            .collect::<Option<Vec<_>>>()?;
        if components.len() == 3 {
            return Some(format!(
                "#{:02x}{:02x}{:02x}",
                components[0], components[1], components[2]
            ));
        }
    }
    let named = match value.as_str() {
        "black" => 0x000000,
        "silver" => 0xc0c0c0,
        "gray" | "grey" => 0x808080,
        "white" => 0xffffff,
        "maroon" => 0x800000,
        "red" => 0xff0000,
        "purple" => 0x800080,
        "fuchsia" | "magenta" => 0xff00ff,
        "green" => 0x008000,
        "lime" => 0x00ff00,
        "olive" => 0x808000,
        "yellow" => 0xffff00,
        "navy" => 0x000080,
        "blue" => 0x0000ff,
        "teal" => 0x008080,
        "aqua" | "cyan" => 0x00ffff,
        "orange" => 0xffa500,
        "windowtext" => 0x000000,
        _ => return None,
    };
    Some(format!("#{named:06x}"))
}

pub(super) fn decode_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    if !hex.starts_with('#') {
        return None;
    }
    let rgb = mochi_core::color::parse_hex_rgb6(hex)?;
    Some(((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
}

/// 剥离微信/网页常见的低饱和正文默认字色（如 `#333333`、`#000000`、`#1f2329` 或深色网页的 `#eeeeee`），
/// 去掉低饱和的默认文字色，保留有明显色相的标注色，使其适配当前主题。
pub(super) fn sanitize_foreground_color(hex: String) -> Option<String> {
    let (r, g, b) = decode_hex_rgb(&hex)?;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let chroma = max - min;
    if chroma <= 18 && (max <= 96 || min >= 210) {
        return None;
    }
    Some(hex)
}

/// 剥离外部网页自带的纯白/浅灰底色（如 `#ffffff`、`#f7f7f7`）与纯黑/深灰画布底色（如 `#1e1e1e`），
/// 仅保留 `<mark>` 及有色相的高亮底色，防止深色模式下出现刺眼的白底补丁。
pub(super) fn sanitize_background_color(hex: String) -> Option<String> {
    let (r, g, b) = decode_hex_rgb(&hex)?;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let chroma = max - min;
    if chroma <= 18 && (min >= 232 || max <= 48) {
        return None;
    }
    Some(hex)
}

pub(super) fn is_ide_preformatted_code_div(element: &ElementRef<'_>) -> bool {
    if element.value().attr("data-mode").is_some() {
        return true;
    }
    let Some(style) = element.attr("style") else {
        return false;
    };
    let lower = style.to_ascii_lowercase();
    let has_pre = lower.split(';').any(|decl| {
        decl.split_once(':').is_some_and(|(k, v)| {
            k.trim() == "white-space" && matches!(v.trim(), "pre" | "pre-wrap")
        })
    });
    if !has_pre {
        return false;
    }
    lower.contains("monospace")
        || lower.contains("consolas")
        || lower.contains("menlo")
        || lower.contains("monaco")
        || lower.contains("courier")
        || lower.contains("jetbrains")
        || lower.contains("fira code")
        || lower.contains("cascadia")
}

pub(super) fn parse_color_component(value: &str) -> Option<u8> {
    if let Some(percent) = value.strip_suffix('%') {
        let number = percent.trim().parse::<f32>().ok()?;
        if !number.is_finite() || !(0.0..=100.0).contains(&number) {
            return None;
        }
        return Some((number * 2.55).round() as u8);
    }
    let number = value.trim().parse::<f32>().ok()?;
    if !number.is_finite() || !(0.0..=255.0).contains(&number) {
        return None;
    }
    Some(number.round() as u8)
}

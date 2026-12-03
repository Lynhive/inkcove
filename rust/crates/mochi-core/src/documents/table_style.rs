//! `.mc` 文档表格样式与面向未来扩展的兼容元数据协议。
//!
//! 设计原则：
//! 1. Markdown 管道表格本体保持 100% 标准 GFM 纯文本，不向 `| --- |` 分隔行塞入非标准语法，
//!    确保老版本渲染器与外部 Markdown 工具（GitHub、Obsidian、Typora、VS Code 等）照常解析表格。
//! 2. 扩展样式通过紧邻表格上方的独立 HTML 注释承载（如 `<!-- mochi-table v="1" borders="three-line" -->`
//!    或通用信封 `<!-- mochi-ext target="table" v="1" borders="three-line" -->`）。
//! 3. 向前兼容：
//!    - 未知属性与更高版本号不会导致解析失败，渲染时自动忽略，写回时原样无损保留；
//!    - 未知框线标记自动忽略，不破坏其余有效框线；
//!    - 未来新增的任意独立 `<!-- mochi-<ext> ... -->` / `<!-- mochi-meta ... -->` / `<!-- mochi-ext ... -->`
//!      扩展注释会被当前渲染器静默忽略（不作为正文渲染），同时在源码中完整保留。

use std::ops::Range;
use std::sync::LazyLock;

use crate::foundation::html::{
    escape_attribute as escape_attr, unescape_attribute as unescape_attr,
};
use regex::Regex;

/// 当前支持的表格元数据协议版本。更高版本按兼容模式尽力读取，不拒绝解析。
pub const CURRENT_VERSION: u32 = 1;

static ATTR_PAIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"([a-zA-Z_][a-zA-Z0-9:._-]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))"#)
        .expect("valid metadata attribute regex")
});

static MOCHI_EXT_FORMAT_MARKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<!--\s*mochi-(?:table|ext|meta)\b[^>]*-->")
        .expect("valid Mochi extension metadata comment regex")
});

/// 表格七条独立框线的显示开关。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TableBorders {
    /// 表格顶部外框线。
    pub top: bool,
    /// 表格底部外框线。
    pub bottom: bool,
    /// 表格左侧外框线。
    pub left: bool,
    /// 表格右侧外框线。
    pub right: bool,
    /// 表头下方的分隔线。
    pub header: bool,
    /// 正文行之间的内部横线。
    pub inner_h: bool,
    /// 列之间的内部竖线。
    pub inner_v: bool,
}

impl Default for TableBorders {
    fn default() -> Self {
        Self::all()
    }
}

/// 常用表格框线预设。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TableBorderPreset {
    All,
    ThreeLine,
    Horizontal,
    Vertical,
    Outer,
    HeaderOnly,
    None,
}

impl TableBorderPreset {
    pub const ALL: [Self; 7] = [
        Self::All,
        Self::ThreeLine,
        Self::Horizontal,
        Self::Vertical,
        Self::Outer,
        Self::HeaderOnly,
        Self::None,
    ];

    pub fn token(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::ThreeLine => "three-line",
            Self::Horizontal => "horizontal",
            Self::Vertical => "vertical",
            Self::Outer => "outer",
            Self::HeaderOnly => "header-only",
            Self::None => "none",
        }
    }

    pub fn borders(self) -> TableBorders {
        match self {
            Self::All => TableBorders::all(),
            Self::ThreeLine => TableBorders::three_line(),
            Self::Horizontal => TableBorders::horizontal(),
            Self::Vertical => TableBorders::vertical(),
            Self::Outer => TableBorders::outer(),
            Self::HeaderOnly => TableBorders::header_only(),
            Self::None => TableBorders::none(),
        }
    }
}

impl TableBorders {
    pub const fn all() -> Self {
        Self {
            top: true,
            bottom: true,
            left: true,
            right: true,
            header: true,
            inner_h: true,
            inner_v: true,
        }
    }

    pub const fn three_line() -> Self {
        Self {
            top: true,
            bottom: true,
            left: false,
            right: false,
            header: true,
            inner_h: false,
            inner_v: false,
        }
    }

    pub const fn horizontal() -> Self {
        Self {
            top: true,
            bottom: true,
            left: false,
            right: false,
            header: true,
            inner_h: true,
            inner_v: false,
        }
    }

    pub const fn vertical() -> Self {
        Self {
            top: false,
            bottom: false,
            left: true,
            right: true,
            header: false,
            inner_h: false,
            inner_v: true,
        }
    }

    pub const fn outer() -> Self {
        Self {
            top: true,
            bottom: true,
            left: true,
            right: true,
            header: false,
            inner_h: false,
            inner_v: false,
        }
    }

    pub const fn header_only() -> Self {
        Self {
            top: false,
            bottom: false,
            left: false,
            right: false,
            header: true,
            inner_h: false,
            inner_v: false,
        }
    }

    pub const fn none() -> Self {
        Self {
            top: false,
            bottom: false,
            left: false,
            right: false,
            header: false,
            inner_h: false,
            inner_v: false,
        }
    }

    pub const fn is_all(self) -> bool {
        self.top
            && self.bottom
            && self.left
            && self.right
            && self.header
            && self.inner_h
            && self.inner_v
    }

    pub fn matching_preset(self) -> Option<TableBorderPreset> {
        TableBorderPreset::ALL
            .into_iter()
            .find(|preset| preset.borders() == self)
    }

    /// 解析框线属性值：支持预设名与任意逗号/空白分隔的边名组合。
    /// 未知令牌自动忽略；若全部令牌均不可识别则返回 `None` 以便回退默认样式。
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();
        match lower.as_str() {
            "all" | "default" | "full" | "grid" => return Some(Self::all()),
            "three-line" | "three_line" | "threeline" | "booktabs" => {
                return Some(Self::three_line())
            }
            "horizontal" | "rows" | "h" => return Some(Self::horizontal()),
            "vertical" | "cols" | "columns" | "v" => return Some(Self::vertical()),
            "outer" | "frame" | "box" => return Some(Self::outer()),
            "header-only" | "header_only" | "headeronly" => return Some(Self::header_only()),
            "none" | "borderless" | "off" => return Some(Self::none()),
            _ => {}
        }

        let mut out = Self::none();
        let mut matched_any = false;
        for token in lower.split(|c: char| c == ',' || c == '+' || c == ';' || c.is_whitespace()) {
            let token = token.trim();
            if token.is_empty() {
                continue;
            }
            match token {
                "top" | "t" => {
                    out.top = true;
                    matched_any = true;
                }
                "bottom" | "b" => {
                    out.bottom = true;
                    matched_any = true;
                }
                "left" | "l" => {
                    out.left = true;
                    matched_any = true;
                }
                "right" | "r" => {
                    out.right = true;
                    matched_any = true;
                }
                "header" | "head" | "thead" | "header-bottom" => {
                    out.header = true;
                    matched_any = true;
                }
                "inner-h" | "inner_h" | "innerh" | "inside-h" | "inside_h" | "row" | "rows" => {
                    out.inner_h = true;
                    matched_any = true;
                }
                "inner-v" | "inner_v" | "innerv" | "inside-v" | "inside_v" | "col" | "cols" => {
                    out.inner_v = true;
                    matched_any = true;
                }
                "outer" | "frame" | "box" => {
                    out.top = true;
                    out.bottom = true;
                    out.left = true;
                    out.right = true;
                    matched_any = true;
                }
                "inner" | "inside" => {
                    out.header = true;
                    out.inner_h = true;
                    out.inner_v = true;
                    matched_any = true;
                }
                "horizontal" => {
                    out.top = true;
                    out.bottom = true;
                    out.header = true;
                    out.inner_h = true;
                    matched_any = true;
                }
                "vertical" => {
                    out.left = true;
                    out.right = true;
                    out.inner_v = true;
                    matched_any = true;
                }
                "three-line" | "three_line" | "booktabs" => {
                    out.top = true;
                    out.header = true;
                    out.bottom = true;
                    matched_any = true;
                }
                "all" | "full" | "grid" => {
                    out = Self::all();
                    matched_any = true;
                }
                "none" | "borderless" => {
                    matched_any = true;
                }
                _ => {
                    // 未知未来令牌：按向前兼容契约静默忽略，不导致整表失效。
                }
            }
        }
        matched_any.then_some(out)
    }

    /// 序列化为简洁规范的文本值（命中预设时输出预设名，否则输出逗号分隔边名）。
    pub fn serialize(self) -> String {
        if let Some(preset) = self.matching_preset() {
            return preset.token().to_owned();
        }
        let mut parts = Vec::with_capacity(7);
        if self.top {
            parts.push("top");
        }
        if self.bottom {
            parts.push("bottom");
        }
        if self.left {
            parts.push("left");
        }
        if self.right {
            parts.push("right");
        }
        if self.header {
            parts.push("header");
        }
        if self.inner_h {
            parts.push("inner-h");
        }
        if self.inner_v {
            parts.push("inner-v");
        }
        parts.join(",")
    }
}

/// 附着在 Markdown/HTML 表格上的扩展样式元数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableMetadata {
    pub version: u32,
    pub borders: TableBorders,
    /// 保留当前版本不认识的未来扩展字段，确保老版本编辑框线时不会擦除新版本属性。
    pub extra_attrs: Vec<(String, String)>,
    /// 原始注释指令名（默认 `mochi-table`，也兼容 `mochi-ext` / `mochi-meta`）。
    pub directive: String,
}

impl Default for TableMetadata {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            borders: TableBorders::all(),
            extra_attrs: Vec::new(),
            directive: "mochi-table".to_owned(),
        }
    }
}

impl TableMetadata {
    pub fn with_borders(borders: TableBorders) -> Self {
        Self {
            borders,
            ..Self::default()
        }
    }

    pub fn is_default(&self) -> bool {
        self.borders.is_all() && self.extra_attrs.is_empty()
    }

    /// 序列化为可落盘的注释行（含末尾换行）。默认样式且无扩展属性时返回空串以保持纯 Markdown。
    pub fn format_comment(&self, newline: &str) -> String {
        if self.is_default() {
            return String::new();
        }
        let directive = if self.directive.is_empty() {
            "mochi-table"
        } else {
            self.directive.as_str()
        };
        let mut out = format!("<!-- {directive}");
        let needs_target = directive.eq_ignore_ascii_case("mochi-ext")
            || directive.eq_ignore_ascii_case("mochi-meta");
        if needs_target
            && !self
                .extra_attrs
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("target") || k.eq_ignore_ascii_case("kind"))
        {
            out.push_str(" target=\"table\"");
        }
        let version = self.version.max(CURRENT_VERSION);
        out.push_str(&format!(" v=\"{version}\""));
        if !self.borders.is_all() {
            out.push_str(&format!(" borders=\"{}\"", self.borders.serialize()));
        }
        for (key, value) in &self.extra_attrs {
            out.push_str(&format!(" {key}=\"{}\"", escape_attr(value)));
        }
        out.push_str(" -->");
        out.push_str(newline);
        out
    }
}

/// 提取 `<!-- <directive> <rest> -->` 的指令名与内部属性串。
fn parse_comment_directive(trimmed: &str) -> Option<(&str, &str)> {
    let inner = trimmed.strip_prefix("<!--")?.strip_suffix("-->")?.trim();
    if inner.is_empty() || inner.contains("<!--") || inner.contains("-->") {
        return None;
    }
    let split = inner.find(char::is_whitespace).unwrap_or(inner.len());
    let directive = &inner[..split];
    let rest = inner[split..].trim();
    Some((directive, rest))
}

fn is_valid_mochi_ext_directive_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(suffix) = lower.strip_prefix("mochi-") else {
        return false;
    };
    if suffix.is_empty() {
        return false;
    }
    // 排除已有专用语义解析器的注释，避免影响高亮容器与代码块。
    if matches!(suffix, "highlight" | "code-block") {
        return false;
    }
    suffix
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// 判断单行是否为 Mochi 扩展元数据注释（当前已知表格注释或未来任意 `mochi-*` 扩展注释）。
///
/// 渲染层可安全忽略这些行，避免老版本把未来新版本的扩展元数据当作普通文本渲染出来。
pub fn is_ignorable_extension_comment_line(line: &str) -> bool {
    let trimmed = line.trim();
    let Some((directive, _)) = parse_comment_directive(trimmed) else {
        return false;
    };
    is_valid_mochi_ext_directive_name(directive)
}

/// 判断一行是否开启了跨多行的 Mochi 扩展元数据块（例如 `<!-- mochi-meta\n...\n-->`）。
pub fn is_multiline_extension_open(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.starts_with("<!--") || trimmed.contains("-->") {
        return false;
    }
    let inner = trimmed[4..].trim_start();
    let split = inner.find(char::is_whitespace).unwrap_or(inner.len());
    let directive = &inner[..split];
    is_valid_mochi_ext_directive_name(directive)
}

/// 解析单行表格元数据注释。支持 `<!-- mochi-table ... -->` 及
/// `<!-- mochi-ext target="table" ... -->` / `<!-- mochi-meta target="table" ... -->`。
pub fn parse_table_metadata_line(line: &str) -> Option<TableMetadata> {
    let trimmed = line.trim();
    let (directive, rest) = parse_comment_directive(trimmed)?;
    let is_table_shorthand = directive.eq_ignore_ascii_case("mochi-table");
    let is_generic_envelope =
        directive.eq_ignore_ascii_case("mochi-ext") || directive.eq_ignore_ascii_case("mochi-meta");
    if !is_table_shorthand && !is_generic_envelope {
        return None;
    }

    let mut version = CURRENT_VERSION;
    let mut borders = TableBorders::all();
    let mut extra_attrs = Vec::new();
    let mut target_is_table = is_table_shorthand;

    for cap in ATTR_PAIR.captures_iter(rest) {
        let key = cap.get(1)?.as_str();
        let raw_val = cap
            .get(2)
            .or_else(|| cap.get(3))
            .or_else(|| cap.get(4))
            .map(|m| m.as_str())
            .unwrap_or("");
        let val = unescape_attr(raw_val);
        if key.eq_ignore_ascii_case("v") || key.eq_ignore_ascii_case("version") {
            if let Ok(parsed) = val.trim().parse::<u32>() {
                version = parsed.max(1);
            }
        } else if key.eq_ignore_ascii_case("borders") || key.eq_ignore_ascii_case("border") {
            if let Some(parsed) = TableBorders::parse(&val) {
                borders = parsed;
            }
        } else if is_generic_envelope
            && (key.eq_ignore_ascii_case("target") || key.eq_ignore_ascii_case("kind"))
        {
            if val.eq_ignore_ascii_case("table") {
                target_is_table = true;
            }
            extra_attrs.push((key.to_owned(), val));
        } else {
            extra_attrs.push((key.to_owned(), val));
        }
    }

    if !target_is_table {
        return None;
    }

    Some(TableMetadata {
        version,
        borders,
        extra_attrs,
        directive: directive.to_ascii_lowercase(),
    })
}

/// 查找紧邻 `table_start` 上方的表格元数据注释，返回 `(注释含换行的字节范围, 元数据)`。
///
/// 若表格上方叠放了多条 Mochi 扩展注释（例如未来的 `<!-- mochi-ext ... -->` 与 `<!-- mochi-table ... -->`），
/// 会在相邻注释块内向上查找，跳过未知扩展注释但不跨越正文或空行。
pub fn metadata_before(source: &str, table_start: usize) -> (Range<usize>, TableMetadata) {
    let Some(prefix) = source.get(..table_start) else {
        return (table_start..table_start, TableMetadata::default());
    };
    let mut scan_end = prefix.len();
    // 允许表格与注释之间紧邻单个换行（LF 或 CRLF），不允许跨空行误附着到上一段的注释。
    let mut line_end_with_break = scan_end;
    if prefix[..scan_end].ends_with("\r\n") {
        scan_end -= 2;
    } else if prefix[..scan_end].ends_with('\n') {
        scan_end -= 1;
    } else {
        return (table_start..table_start, TableMetadata::default());
    }

    loop {
        let line_start = prefix[..scan_end].rfind('\n').map_or(0, |idx| idx + 1);
        let line = prefix[line_start..scan_end].trim_end_matches('\r');
        if let Some(meta) = parse_table_metadata_line(line) {
            return (line_start..line_end_with_break, meta);
        }
        // 若遇到其它未知的 Mochi 扩展注释（例如未来版本添加的伴生元数据），继续向上找表格样式注释，
        // 但遇到空行或普通文本立即停止。
        if !is_ignorable_extension_comment_line(line) {
            break;
        }
        if line_start == 0 {
            break;
        }
        line_end_with_break = line_start;
        scan_end = line_start;
        if prefix[..scan_end].ends_with("\r\n") {
            scan_end -= 2;
        } else if prefix[..scan_end].ends_with('\n') {
            scan_end -= 1;
        } else {
            break;
        }
    }

    (table_start..table_start, TableMetadata::default())
}

/// 返回附着在 `table_start` 上方的全部连续扩展元数据注释区间（用于整体删除/移动表格与 `mochi-blocks` 归并）。
pub fn attached_metadata_range(source: &str, table_start: usize) -> Range<usize> {
    let Some(prefix) = source.get(..table_start) else {
        return table_start..table_start;
    };
    let mut scan_end = prefix.len();
    if prefix[..scan_end].ends_with("\r\n") {
        scan_end -= 2;
    } else if prefix[..scan_end].ends_with('\n') {
        scan_end -= 1;
    } else {
        return table_start..table_start;
    }

    let mut start = table_start;
    loop {
        let line_start = prefix[..scan_end].rfind('\n').map_or(0, |idx| idx + 1);
        let line = prefix[line_start..scan_end].trim_end_matches('\r');
        if parse_table_metadata_line(line).is_some() || is_ignorable_extension_comment_line(line) {
            start = line_start;
            if line_start == 0 {
                break;
            }
            scan_end = line_start;
            if prefix[..scan_end].ends_with("\r\n") {
                scan_end -= 2;
            } else if prefix[..scan_end].ends_with('\n') {
                scan_end -= 1;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    start..table_start
}

/// 检测已屏蔽代码块后的源码中是否包含 `.mc` 表格或通用扩展元数据注释。
pub fn has_mochi_extension_comment(masked_code: &str) -> bool {
    MOCHI_EXT_FORMAT_MARKER.is_match(masked_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_presets_and_custom_edge_combinations() {
        assert_eq!(TableBorders::parse("all"), Some(TableBorders::all()));
        assert_eq!(
            TableBorders::parse("three-line"),
            Some(TableBorders::three_line())
        );
        assert_eq!(
            TableBorders::parse("booktabs"),
            Some(TableBorders::three_line())
        );
        assert_eq!(
            TableBorders::parse("horizontal"),
            Some(TableBorders::horizontal())
        );
        assert_eq!(
            TableBorders::parse("vertical"),
            Some(TableBorders::vertical())
        );
        assert_eq!(TableBorders::parse("outer"), Some(TableBorders::outer()));
        assert_eq!(
            TableBorders::parse("header-only"),
            Some(TableBorders::header_only())
        );
        assert_eq!(TableBorders::parse("none"), Some(TableBorders::none()));

        let custom = TableBorders::parse("top,bottom,header,left").unwrap();
        assert!(custom.top && custom.bottom && custom.header && custom.left);
        assert!(!custom.right && !custom.inner_h && !custom.inner_v);
        assert_eq!(custom.serialize(), "top,bottom,left,header");
    }

    #[test]
    fn forward_compatibility_ignores_unknown_tokens_and_preserves_extra_attrs() {
        // 未来版本新增属性 zebra/caption 与更高版本号 v="3" 以及未知框线令牌 double-bottom
        let line = r#"<!-- mochi-table v="3" borders="top,header,bottom,double-bottom" zebra="true" caption="表 1 & 说明" -->"#;
        let mut meta = parse_table_metadata_line(line).expect("must parse future metadata");
        assert_eq!(meta.version, 3);
        assert_eq!(meta.borders, TableBorders::three_line());
        assert_eq!(
            meta.extra_attrs,
            vec![
                ("zebra".into(), "true".into()),
                ("caption".into(), "表 1 & 说明".into()),
            ]
        );

        // 老版本修改 borders 后写回，未知属性必须无损保留
        meta.borders = TableBorders::horizontal();
        let saved = meta.format_comment("\n");
        assert!(saved.contains(r#"v="3""#));
        assert!(saved.contains(r#"borders="horizontal""#));
        assert!(saved.contains(r#"zebra="true""#));
        assert!(saved.contains(r#"caption="表 1 &amp; 说明""#));

        // 即使把 borders 重置为默认 all，只要存在未来扩展属性，仍保留该注释避免数据丢失
        meta.borders = TableBorders::all();
        let saved_default = meta.format_comment("\n");
        assert!(!saved_default.is_empty());
        assert!(saved_default.contains(r#"zebra="true""#));
    }

    #[test]
    fn generic_envelope_and_unknown_future_extensions_are_supported() {
        let generic = r#"<!-- mochi-ext target="table" v="1" borders="outer" -->"#;
        let meta = parse_table_metadata_line(generic).unwrap();
        assert_eq!(meta.borders, TableBorders::outer());
        assert_eq!(meta.directive, "mochi-ext");

        // 未来新增的未知扩展注释：被识别为可安全忽略的扩展注释，不误伤已有语法
        assert!(is_ignorable_extension_comment_line(
            r#"<!-- mochi-future-widget v="2" mode="compact" -->"#
        ));
        assert!(is_ignorable_extension_comment_line(
            r#"<!-- mochi-meta target="paragraph" indent="2" -->"#
        ));
        assert!(!is_ignorable_extension_comment_line(
            r#"<!-- mochi-code-block title="a" -->"#
        ));
        assert!(!is_ignorable_extension_comment_line(
            r#"<!-- mochi-highlight color="blue" -->"#
        ));
        assert!(!is_ignorable_extension_comment_line(
            r#"<!-- ordinary user comment -->"#
        ));
    }

    #[test]
    fn metadata_before_finds_comment_across_crlf_and_stacked_future_extensions() {
        let src = concat!(
            "前文\r\n",
            "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->\r\n",
            "<!-- mochi-table v=\"1\" borders=\"three-line\" -->\r\n",
            "<!-- mochi-future-style theme=\"academic\" -->\r\n",
            "| A | B |\r\n",
            "| --- | --- |\r\n",
            "| 1 | 2 |\r\n",
        );
        let table_start = src.find("| A | B |").unwrap();
        let (range, meta) = metadata_before(src, table_start);
        assert_eq!(meta.borders, TableBorders::three_line());
        assert_eq!(
            &src[range],
            "<!-- mochi-table v=\"1\" borders=\"three-line\" -->\r\n"
        );

        let attached = attached_metadata_range(src, table_start);
        assert_eq!(
            &src[attached],
            concat!(
                "<!-- mochi-table v=\"1\" borders=\"three-line\" -->\r\n",
                "<!-- mochi-future-style theme=\"academic\" -->\r\n",
            )
        );
    }

    #[test]
    fn blank_line_prevents_attaching_unrelated_comment_to_table() {
        let src = "<!-- mochi-table borders=\"none\" -->\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n";
        let table_start = src.find("| A | B |").unwrap();
        let (range, meta) = metadata_before(src, table_start);
        assert!(range.is_empty());
        assert_eq!(meta.borders, TableBorders::all());
    }
}

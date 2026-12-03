//! 目录树图案库只解析一次，稳定 id 与显示标签分开保存。

use std::collections::HashMap;
use std::sync::OnceLock;

use super::{parse_path, FillRule, Icon, IconFill, IconShape, PathCmd, ShapeStyle};

const RAW: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/tree-icons.json"
));

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Style {
    Color,
    Solid,
}

impl Style {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Solid => "solid",
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Color => mochi_i18n::text("icons.style.color"),
            Self::Solid => mochi_i18n::text("icons.style.solid"),
        }
    }
}

pub(super) struct Asset {
    pub label: String,
    pub category: String,
    pub label_key: String,
    pub category_key: String,
    pub search_terms: String,
    pub style: Style,
    pub view_box: f32,
    pub shapes: Vec<IconShape>,
}

pub(super) fn get(icon: Icon) -> Option<&'static Asset> {
    table().get(icon.0)
}

pub(super) fn named(name: &str) -> Option<Icon> {
    table()
        .get_key_value(name)
        .map(|(name, _)| Icon(name.as_str()))
}

pub(super) fn catalog() -> Vec<Icon> {
    let mut icons = table().iter().collect::<Vec<_>>();
    icons.sort_by(|(left_id, left), (right_id, right)| {
        left.style.cmp(&right.style).then(left_id.cmp(right_id))
    });
    icons.into_iter().map(|(id, _)| Icon(id.as_str())).collect()
}

fn table() -> &'static HashMap<String, Asset> {
    static CELL: OnceLock<HashMap<String, Asset>> = OnceLock::new();
    CELL.get_or_init(|| parse_table(RAW).expect("嵌入的 tree-icons.json 图案资源无效"))
}

fn parse_table(raw: &str) -> Option<HashMap<String, Asset>> {
    let data: serde_json::Value = serde_json::from_str(raw).ok()?;
    if data["version"].as_u64()? != 1 {
        return None;
    }
    let mut assets = HashMap::new();
    for entry in data["icons"].as_array()? {
        let id = nonempty(&entry["id"])?;
        let label = nonempty(&entry["label"])?;
        let category = nonempty(&entry["category"])?;
        let search_terms = collect_search_terms(entry, id, label, category)?;
        let style = match entry["style"].as_str()? {
            "color" => Style::Color,
            "solid" => Style::Solid,
            _ => return None,
        };
        let view_box = entry["viewBox"].as_f64()? as f32;
        if !view_box.is_finite() || view_box <= 0.0 {
            return None;
        }
        let mut shapes = Vec::new();
        for shape in entry["shapes"].as_array()? {
            let d = shape["d"].as_str()?;
            if !valid_path_syntax(d) {
                return None;
            }
            let cmds = parse_path(d);
            if !valid_commands(&cmds) {
                return None;
            }
            let fill = parse_fill(shape["fill"].as_str()?)?;
            if style == Style::Solid && fill != IconFill::CurrentColor {
                return None;
            }
            let fill_rule = match shape.get("fillRule") {
                None => FillRule::Nonzero,
                Some(value) => match value.as_str()? {
                    "nonzero" => FillRule::Nonzero,
                    "evenodd" => FillRule::EvenOdd,
                    _ => return None,
                },
            };
            shapes.push(IconShape {
                cmds,
                style: ShapeStyle::Fill(fill),
                fill_rule,
            });
        }
        if shapes.is_empty() || assets.contains_key(id) {
            return None;
        }
        assets.insert(
            id.to_owned(),
            Asset {
                label: label.to_owned(),
                category: category.to_owned(),
                label_key: format!("icons.label.{id}"),
                category_key: format!("icons.category.{id}"),
                search_terms,
                style,
                view_box,
                shapes,
            },
        );
    }
    Some(assets)
}

fn nonempty(value: &serde_json::Value) -> Option<&str> {
    let text = value.as_str()?;
    (!text.trim().is_empty()).then_some(text)
}

fn collect_search_terms(
    entry: &serde_json::Value,
    id: &str,
    label: &str,
    category: &str,
) -> Option<String> {
    let mut terms = vec![id, label, category];
    for field in ["labelEn", "sourcePath"] {
        if let Some(value) = entry.get(field) {
            terms.push(value.as_str()?);
        }
    }
    for field in ["search_terms", "tags"] {
        if let Some(value) = entry.get(field) {
            for term in value.as_array()? {
                terms.push(term.as_str()?);
            }
        }
    }
    Some(terms.join(" "))
}

fn parse_fill(fill: &str) -> Option<IconFill> {
    if fill == "currentColor" {
        return Some(IconFill::CurrentColor);
    }
    let hex = fill.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    mochi_core::color::parse_hex_rgb6(hex).map(IconFill::Rgb)
}

/// 新资源禁止残缺命令或非有限数字，避免宽容的旧 SVG 解析器悄悄丢掉路径片段。
fn valid_path_syntax(d: &str) -> bool {
    let bytes = d.as_bytes();
    let mut at = 0;
    let mut first = true;
    while at < bytes.len() {
        skip_separators(bytes, &mut at);
        if at == bytes.len() {
            break;
        }
        let cmd = bytes[at].to_ascii_uppercase();
        at += 1;
        if first && cmd != b'M' {
            return false;
        }
        first = false;
        let arity = match cmd {
            b'M' | b'L' | b'T' => 2,
            b'H' | b'V' => 1,
            b'C' => 6,
            b'S' | b'Q' => 4,
            b'A' => 7,
            b'Z' => 0,
            _ => return false,
        };
        let mut count = 0;
        loop {
            skip_separators(bytes, &mut at);
            if at == bytes.len() || bytes[at].is_ascii_alphabetic() {
                break;
            }
            if arity == 0 {
                return false;
            }
            let Some(value) = read_number(bytes, &mut at) else {
                return false;
            };
            if cmd == b'A' && matches!(count % arity, 3 | 4) && value != 0.0 && value != 1.0 {
                return false;
            }
            count += 1;
        }
        if arity != 0 && (count == 0 || count % arity != 0) {
            return false;
        }
    }
    !first
}

fn skip_separators(bytes: &[u8], at: &mut usize) {
    while *at < bytes.len() && (bytes[*at].is_ascii_whitespace() || bytes[*at] == b',') {
        *at += 1;
    }
}

fn read_number(bytes: &[u8], at: &mut usize) -> Option<f32> {
    let start = *at;
    if matches!(bytes.get(*at), Some(b'+' | b'-')) {
        *at += 1;
    }
    let mut digits = 0;
    while bytes.get(*at).is_some_and(u8::is_ascii_digit) {
        *at += 1;
        digits += 1;
    }
    if bytes.get(*at) == Some(&b'.') {
        *at += 1;
        while bytes.get(*at).is_some_and(u8::is_ascii_digit) {
            *at += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    if matches!(bytes.get(*at), Some(b'e' | b'E')) {
        *at += 1;
        if matches!(bytes.get(*at), Some(b'+' | b'-')) {
            *at += 1;
        }
        let exponent_start = *at;
        while bytes.get(*at).is_some_and(u8::is_ascii_digit) {
            *at += 1;
        }
        if *at == exponent_start {
            return None;
        }
    }
    let value = std::str::from_utf8(&bytes[start..*at])
        .ok()?
        .parse::<f32>()
        .ok()?;
    value.is_finite().then_some(value)
}

fn valid_commands(cmds: &[PathCmd]) -> bool {
    matches!(cmds.first(), Some(PathCmd::MoveTo(..)))
        && cmds.iter().any(|cmd| {
            matches!(
                cmd,
                PathCmd::LineTo(..) | PathCmd::CubicTo(..) | PathCmd::ArcTo { .. }
            )
        })
        && cmds.iter().all(|cmd| match *cmd {
            PathCmd::MoveTo(x, y) | PathCmd::LineTo(x, y) => [x, y].iter().all(|p| p.is_finite()),
            PathCmd::CubicTo(a, b, c, d, e, f) => [a, b, c, d, e, f].iter().all(|p| p.is_finite()),
            PathCmd::ArcTo {
                rx,
                ry,
                rotation,
                x,
                y,
                ..
            } => [rx, ry, rotation, x, y].iter().all(|p| p.is_finite()),
            PathCmd::Close => true,
        })
}

#[cfg(test)]
mod tests;

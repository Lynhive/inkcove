//! YAML Frontmatter 可视化属性栏（Properties Header）：
//! Visual 模式隐藏 `---` 源码后，在文件标题下方渲染可折叠直角胶囊（标签 `#tag`、别名 `aliases`、状态、日期及自定义属性），
//! 支持点击增删改，并一键联动结构化搜索（如 `[状态:待复习]` / `#tag`）。

use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::text::{ellipsize, measure};
use super::theme::{self, Palette};
use crate::ui::interaction::HitList;

const HEADER_H: f32 = 24.0;
const ROW_H: f32 = 24.0;
const ROW_GAP: f32 = 6.0;
const CHIP_GAP: f32 = 6.0;
const BOTTOM_PAD: f32 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropKind {
    Tags,
    Aliases,
    Status,
    Date,
    Custom,
}

impl PropKind {
    pub fn classify(key: &str) -> Self {
        match key.trim().to_lowercase().as_str() {
            "tags" | "tag" | "标签" => Self::Tags,
            "aliases" | "alias" | "别名" => Self::Aliases,
            "status" | "状态" => Self::Status,
            "date" | "created" | "updated" | "日期" => Self::Date,
            _ => Self::Custom,
        }
    }

    pub fn is_list(self) -> bool {
        matches!(self, Self::Tags | Self::Aliases)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub key: String,
    pub kind: PropKind,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditTarget {
    Scalar { key: String },
    ListItem { key: String, index: usize },
    NewListItem { key: String },
    NewProperty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hit {
    InitFrontmatter,
    ToggleCollapse,
    AddPropertyMenu,
    Edit(EditTarget),
    RemoveListItem { key: String, index: usize },
    RemoveProperty { key: String },
    StructuredSearch { query: String },
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub bounds: Rect,
    pub hits: Vec<(Rect, Hit)>,
    pub active_input_rect: Option<Rect>,
    pub extra_height: f32,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<&Hit> {
        HitList::new(&self.hits).last_at(x, y).map(|(_, h)| h)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditingSnapshot {
    pub target: EditTarget,
    pub text: String,
    pub cursor: usize,
    pub selection: Option<(usize, usize)>,
}

pub struct PaintState<'a> {
    pub collapsed: bool,
    pub hover: Option<&'a Hit>,
    pub editing: Option<(&'a EditTarget, &'a str)>,
    pub editing_cursor: usize,
    pub editing_selection: Option<(usize, usize)>,
}

#[derive(Debug, Clone)]
struct ParsedProp {
    key: String,
    kind: PropKind,
    values: Vec<String>,
    is_array: bool,
    multiline_list: bool,
    item_indent: String,
    raw_lines: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
enum FmEntry {
    Raw {
        key: Option<String>,
        lines: Vec<String>,
    },
    Prop(ParsedProp),
}

#[derive(Debug, Clone)]
struct FrontmatterDoc {
    entries: Vec<FmEntry>,
    closing: String,
    newline: &'static str,
    fm_end: usize,
}

fn detect_newline(source: &str) -> &'static str {
    if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// 返回 `source[..body_start]` 中 YAML Frontmatter 闭合分隔线（含行尾换行）的精确结束字节偏移。
/// 若闭合 `---` 与 `body_start` 之间存在独立块标记注释，不会将其误算进 Frontmatter。
pub fn frontmatter_end(source: &str, body_start: usize) -> usize {
    if body_start == 0 || body_start > source.len() {
        return 0;
    }
    match mochi_blocks::markdown_lite::frontmatter_boundary(
        &source[..body_start],
        mochi_blocks::markdown_lite::FrontmatterPolicy {
            trim_opening: true,
            trim_closing: true,
            require_opening_newline: false,
            ..mochi_blocks::markdown_lite::FrontmatterPolicy::markdown()
        },
    ) {
        mochi_blocks::markdown_lite::FrontmatterBoundary::Closed { end, .. } => end,
        mochi_blocks::markdown_lite::FrontmatterBoundary::Absent
        | mochi_blocks::markdown_lite::FrontmatterBoundary::Unclosed { .. } => 0,
    }
}

fn split_flow_list(inner: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && quote == Some('"') {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            cur.push(ch);
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            cur.push(ch);
            continue;
        }
        if ch == ',' {
            let cleaned = clean_yaml_scalar(cur.trim());
            if !cleaned.is_empty() {
                out.push(cleaned);
            }
            cur.clear();
            continue;
        }
        cur.push(ch);
    }
    let cleaned = clean_yaml_scalar(cur.trim());
    if !cleaned.is_empty() {
        out.push(cleaned);
    }
    out
}

fn strip_inline_yaml_comment(v: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut prev_ws = false;
    for (idx, ch) in v.char_indices() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            prev_ws = false;
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            prev_ws = false;
            continue;
        }
        if ch == '#' && prev_ws {
            return v[..idx].trim_end();
        }
        prev_ws = ch.is_whitespace();
    }
    v
}

fn is_simple_sequence_line(line: &str) -> bool {
    let t = line.trim();
    let Some(rest) = t.strip_prefix("- ").or_else(|| (t == "-").then_some("")) else {
        return false;
    };
    let rest = rest.trim();
    if rest.is_empty() {
        return true;
    }
    if (rest.starts_with('"') && rest.ends_with('"'))
        || (rest.starts_with('\'') && rest.ends_with('\''))
    {
        return true;
    }
    // `- name: Alice` 属于嵌套对象列表项，应保留原样不强拆为标量
    !rest.contains(": ") && !rest.ends_with(':')
}

impl FrontmatterDoc {
    fn parse(source: &str, body_start: usize) -> Self {
        let newline = detect_newline(source);
        let fm_end = frontmatter_end(source, body_start);
        if fm_end == 0 {
            return Self {
                entries: Vec::new(),
                closing: "---".to_owned(),
                newline,
                fm_end: 0,
            };
        }
        let raw_lines: Vec<&str> = source[..fm_end]
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .collect();
        let mut content_end = raw_lines.len();
        if raw_lines.last().is_some_and(|l| l.is_empty()) {
            content_end -= 1;
        }
        let closing = raw_lines
            .get(content_end.saturating_sub(1))
            .map(|l| l.trim().to_owned())
            .filter(|l| l == "---" || l == "...")
            .unwrap_or_else(|| "---".to_owned());
        let body_lines = if content_end >= 2 {
            &raw_lines[1..content_end - 1]
        } else {
            &[][..]
        };

        let mut entries = Vec::new();
        let mut i = 0;
        while i < body_lines.len() {
            let raw = body_lines[i];
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                entries.push(FmEntry::Raw {
                    key: None,
                    lines: vec![raw.to_owned()],
                });
                i += 1;
                continue;
            }
            let top_level =
                !raw.starts_with(' ') && !raw.starts_with('\t') && !trimmed.starts_with('-');
            if top_level {
                if let Some((k_raw, v_raw)) = raw.split_once(':') {
                    let key = k_raw.trim().to_owned();
                    if !key.is_empty() {
                        let v_trimmed = strip_inline_yaml_comment(v_raw.trim());
                        let mut j = i + 1;
                        while j < body_lines.len() {
                            let next = body_lines[j];
                            let nt = next.trim();
                            if nt.is_empty() {
                                let has_more_indented = body_lines[j + 1..]
                                    .iter()
                                    .find(|l| !l.trim().is_empty())
                                    .is_some_and(|l| l.starts_with(' ') || l.starts_with('\t'));
                                if has_more_indented {
                                    j += 1;
                                    continue;
                                }
                                break;
                            }
                            if next.starts_with(' ') || next.starts_with('\t') {
                                j += 1;
                                continue;
                            }
                            if v_trimmed.is_empty() && is_simple_sequence_line(next) {
                                j += 1;
                                continue;
                            }
                            break;
                        }
                        let group: Vec<String> =
                            body_lines[i..j].iter().map(|s| (*s).to_owned()).collect();
                        i = j;

                        let cont = &group[1..];
                        let has_non_comment_cont = cont
                            .iter()
                            .any(|l| !l.trim().is_empty() && !l.trim().starts_with('#'));
                        let all_cont_sequences = cont.iter().all(|l| {
                            let lt = l.trim();
                            lt.is_empty() || lt.starts_with('#') || is_simple_sequence_line(l)
                        });
                        let is_block_or_inline_map = v_trimmed.starts_with('|')
                            || v_trimmed.starts_with('>')
                            || (v_trimmed.starts_with('{') && v_trimmed.ends_with('}'))
                            || (has_non_comment_cont
                                && (!v_trimmed.is_empty() || !all_cont_sequences));

                        if is_block_or_inline_map {
                            entries.push(FmEntry::Raw {
                                key: Some(key),
                                lines: group,
                            });
                            continue;
                        }

                        let kind = PropKind::classify(&key);
                        let mut is_array = kind.is_list();
                        let mut multiline_list = false;
                        let mut item_indent = String::from("  ");
                        let raw_values = if v_trimmed.is_empty() && has_non_comment_cont {
                            is_array = true;
                            multiline_list = true;
                            if let Some(first_seq) =
                                cont.iter().find(|l| is_simple_sequence_line(l))
                            {
                                let lead = first_seq.len() - first_seq.trim_start().len();
                                item_indent = first_seq[..lead].to_owned();
                            }
                            cont.iter()
                                .filter_map(|l| {
                                    let lt = l.trim();
                                    if lt.is_empty() || lt.starts_with('#') {
                                        return None;
                                    }
                                    let item =
                                        lt.strip_prefix("- ").or_else(|| lt.strip_prefix('-'))?;
                                    let val =
                                        clean_yaml_scalar(strip_inline_yaml_comment(item.trim()));
                                    (!val.is_empty()).then_some(val)
                                })
                                .collect()
                        } else if v_trimmed.starts_with('[') && v_trimmed.ends_with(']') {
                            is_array = true;
                            split_flow_list(&v_trimmed[1..v_trimmed.len() - 1])
                        } else if kind == PropKind::Tags
                            && (v_trimmed.contains(',') || v_trimmed.contains(' '))
                        {
                            is_array = true;
                            v_trimmed
                                .split([',', ' '])
                                .map(|part| {
                                    clean_yaml_scalar(part.trim())
                                        .trim_start_matches('#')
                                        .to_owned()
                                })
                                .filter(|s| !s.is_empty())
                                .collect()
                        } else if v_trimmed.is_empty() {
                            Vec::new()
                        } else {
                            vec![clean_yaml_scalar(v_trimmed)]
                        };

                        let values = if kind == PropKind::Tags {
                            raw_values
                                .into_iter()
                                .map(|t| t.trim_start_matches('#').to_owned())
                                .filter(|t| !t.is_empty())
                                .collect()
                        } else {
                            raw_values
                        };
                        if values.len() > 1 {
                            is_array = true;
                        }
                        entries.push(FmEntry::Prop(ParsedProp {
                            key,
                            kind,
                            values,
                            is_array,
                            multiline_list,
                            item_indent,
                            raw_lines: Some(group),
                        }));
                        continue;
                    }
                }
            }
            entries.push(FmEntry::Raw {
                key: None,
                lines: vec![raw.to_owned()],
            });
            i += 1;
        }

        Self {
            entries,
            closing,
            newline,
            fm_end,
        }
    }

    fn serialize(&self) -> String {
        let has_meaningful = self.entries.iter().any(|e| match e {
            FmEntry::Prop(_) => true,
            FmEntry::Raw { lines, .. } => lines.iter().any(|l| !l.trim().is_empty()),
        });
        if !has_meaningful {
            return String::new();
        }
        let nl = self.newline;
        let mut out = format!("---{nl}");
        for entry in &self.entries {
            match entry {
                FmEntry::Raw { lines, .. } => {
                    for line in lines {
                        out.push_str(line);
                        out.push_str(nl);
                    }
                }
                FmEntry::Prop(p) => {
                    if let Some(raw_lines) = &p.raw_lines {
                        for line in raw_lines {
                            out.push_str(line);
                            out.push_str(nl);
                        }
                    } else {
                        serialize_prop_into(&mut out, p, nl);
                    }
                }
            }
        }
        out.push_str(&self.closing);
        out.push_str(nl);
        out
    }

    fn rebuild(&self, source: &str) -> String {
        let tail = &source[self.fm_end.min(source.len())..];
        let fm = self.serialize();
        if fm.is_empty() {
            tail.to_owned()
        } else {
            format!("{fm}{tail}")
        }
    }
}

fn serialize_prop_into(out: &mut String, p: &ParsedProp, nl: &str) {
    if p.kind.is_list() || p.is_array || p.values.len() > 1 {
        if p.values.is_empty() {
            out.push_str(&format!("{}: []{nl}", p.key));
        } else if p.multiline_list {
            out.push_str(&format!("{}:{nl}", p.key));
            for v in &p.values {
                let item = if p.kind == PropKind::Tags {
                    v.trim_start_matches('#')
                } else {
                    v.as_str()
                };
                out.push_str(&format!(
                    "{}- {}{nl}",
                    p.item_indent,
                    format_yaml_scalar(item)
                ));
            }
        } else {
            let items: Vec<String> = p
                .values
                .iter()
                .map(|v| {
                    let item = if p.kind == PropKind::Tags {
                        v.trim_start_matches('#')
                    } else {
                        v.as_str()
                    };
                    format_yaml_scalar(item)
                })
                .collect();
            out.push_str(&format!("{}: [{}]{nl}", p.key, items.join(", ")));
        }
    } else {
        let v = p.values.first().map_or("", String::as_str);
        if v.is_empty() {
            out.push_str(&format!("{}:{nl}", p.key));
        } else {
            out.push_str(&format!("{}: {}{nl}", p.key, format_yaml_scalar(v)));
        }
    }
}

/// 解析文档头部 `source[..body_start]` 内的 YAML Frontmatter 属性列表。
pub fn parse_frontmatter(source: &str, body_start: usize) -> Vec<Property> {
    let doc = FrontmatterDoc::parse(source, body_start);
    doc.entries
        .into_iter()
        .filter_map(|e| match e {
            FmEntry::Prop(p) => Some(Property {
                key: p.key,
                kind: p.kind,
                values: p.values,
            }),
            FmEntry::Raw { .. } => None,
        })
        .collect()
}

pub fn structured_query_for(kind: PropKind, key: &str, value: &str) -> String {
    let v = value.trim();
    match kind {
        PropKind::Tags => format!("#{}", v.trim_start_matches('#')),
        PropKind::Status => format!("[状态:{v}]"),
        PropKind::Date => format!("[日期:{v}]"),
        PropKind::Aliases => format!("[别名:{v}]"),
        PropKind::Custom => format!("[{}:{v}]", key.trim()),
    }
}

/// 计算属性栏在 Visual 模式下为正文额外增加的垂直偏移。
/// 无 Frontmatter 的普通笔记严格返回 `0.0`，不改变既有正文与光标坐标。
pub fn extra_body_offset(
    area: Rect,
    source: &str,
    body_start: usize,
    raw_source: bool,
    collapsed: bool,
    editing: Option<(&EditTarget, &str)>,
) -> f32 {
    if raw_source || body_start == 0 {
        return 0.0;
    }
    compute_layout(
        area, 0.0, source, body_start, raw_source, collapsed, editing,
    )
    .extra_height
}

pub fn compute_layout(
    area: Rect,
    scroll: f32,
    source: &str,
    body_start: usize,
    raw_source: bool,
    collapsed: bool,
    editing: Option<(&EditTarget, &str)>,
) -> Layout {
    if raw_source || area.is_empty() {
        return Layout::default();
    }
    let prefs = super::editor_preferences::current();
    let left = area.left + prefs.padding_left;
    let content_w = super::document::content_width(area).max(160.0);
    let divider_y = area.top + prefs.padding_top + super::file_title::body_offset() - 33.0 - scroll;

    // 无 Frontmatter 时仅在标题底部分隔线上方右侧放一个轻量的直角 [+ 属性] 入口，零额外高度。
    if body_start == 0 {
        let label = mochi_i18n::text("ui.properties.add");
        let w = (measure(label, TextStyle::Tiny) + 22.0).max(58.0);
        let btn = Rect::from_size((left + content_w - w).max(left), divider_y - 24.0, w, 20.0);
        return Layout {
            bounds: btn,
            hits: vec![(btn, Hit::InitFrontmatter)],
            active_input_rect: None,
            extra_height: 0.0,
        };
    }

    let props = parse_frontmatter(source, body_start);
    let start_y = divider_y + 8.0;
    let mut hits = Vec::new();
    let mut active_input_rect = None;

    // 顶部折叠行
    let header_title = mochi_i18n::text("ui.properties.header");
    let count_text = format!("{header_title} ({})", props.len());
    let toggle_w = (measure(&count_text, TextStyle::Caption) + 24.0).max(88.0);
    let toggle_rect = Rect::from_size(left, start_y, toggle_w, HEADER_H);
    hits.push((toggle_rect, Hit::ToggleCollapse));

    let add_lbl = mochi_i18n::text("ui.properties.add");
    let add_w = (measure(add_lbl, TextStyle::Tiny) + 22.0).max(62.0);
    let add_rect = Rect::from_size(
        (left + content_w - add_w).max(toggle_rect.right + 8.0),
        start_y + 2.0,
        add_w,
        HEADER_H - 4.0,
    );
    hits.push((add_rect, Hit::AddPropertyMenu));

    if collapsed && editing.is_none() {
        let total_h = HEADER_H + BOTTOM_PAD;
        return Layout {
            bounds: Rect::from_size(left, start_y, content_w, total_h),
            hits,
            active_input_rect: None,
            extra_height: total_h,
        };
    }

    let mut x = left;
    let mut y = start_y + HEADER_H + 6.0;
    let max_x = left + content_w;

    let place_chip = |w: f32, x: &mut f32, y: &mut f32| -> Rect {
        let w = w.min(content_w);
        if *x > left && *x + w > max_x {
            *x = left;
            *y += ROW_H + ROW_GAP;
        }
        let r = Rect::from_size(*x, *y, w, ROW_H);
        *x += w + CHIP_GAP;
        r
    };

    for prop in &props {
        match prop.kind {
            PropKind::Tags | PropKind::Aliases => {
                let prefix = if prop.kind == PropKind::Tags {
                    "#"
                } else {
                    mochi_i18n::text("ui.properties_header.alias_prefix")
                };
                for (idx, val) in prop.values.iter().enumerate() {
                    let target = EditTarget::ListItem {
                        key: prop.key.clone(),
                        index: idx,
                    };
                    let is_editing = editing.is_some_and(|(t, _)| *t == target);
                    let display = if is_editing {
                        format!("{prefix}{}", editing.map_or("", |(_, buf)| buf))
                    } else {
                        format!("{prefix}{val}")
                    };
                    let text_w = (measure(&display, TextStyle::Tiny) + 14.0).clamp(44.0, 220.0);
                    let search_w = 18.0;
                    let del_w = 18.0;
                    let total_w = if is_editing {
                        (text_w + 24.0).max(96.0)
                    } else {
                        text_w + search_w + del_w
                    };
                    let chip = place_chip(total_w, &mut x, &mut y);
                    if is_editing {
                        active_input_rect = Some(chip);
                        hits.push((chip, Hit::Edit(target)));
                    } else {
                        let edit_r = Rect::new(
                            chip.left,
                            chip.top,
                            chip.right - search_w - del_w,
                            chip.bottom,
                        );
                        let search_r =
                            Rect::new(edit_r.right, chip.top, edit_r.right + search_w, chip.bottom);
                        let del_r = Rect::new(search_r.right, chip.top, chip.right, chip.bottom);
                        hits.push((edit_r, Hit::Edit(target)));
                        hits.push((
                            search_r,
                            Hit::StructuredSearch {
                                query: structured_query_for(prop.kind, &prop.key, val),
                            },
                        ));
                        hits.push((
                            del_r,
                            Hit::RemoveListItem {
                                key: prop.key.clone(),
                                index: idx,
                            },
                        ));
                    }
                }
                // 追加列表项胶囊 `[+ #标签]` / `[+ 别名]`
                let add_target = EditTarget::NewListItem {
                    key: prop.key.clone(),
                };
                let is_adding = editing.is_some_and(|(t, _)| *t == add_target);
                let add_text = if is_adding {
                    format!(
                        "{}{}",
                        if prop.kind == PropKind::Tags {
                            "#"
                        } else {
                            mochi_i18n::text("ui.properties_header.alias_prefix")
                        },
                        editing.map_or("", |(_, buf)| buf)
                    )
                } else if prop.kind == PropKind::Tags {
                    mochi_i18n::text("ui.properties_header.add_tag").to_owned()
                } else {
                    mochi_i18n::text("ui.properties_header.add_alias").to_owned()
                };
                let w = if is_adding {
                    (measure(&add_text, TextStyle::Tiny) + 32.0).max(96.0)
                } else {
                    measure(&add_text, TextStyle::Tiny) + 16.0
                };
                let add_chip = place_chip(w, &mut x, &mut y);
                if is_adding {
                    active_input_rect = Some(add_chip);
                }
                hits.push((add_chip, Hit::Edit(add_target)));
            }
            PropKind::Status | PropKind::Date | PropKind::Custom => {
                let target = EditTarget::Scalar {
                    key: prop.key.clone(),
                };
                let is_editing = editing.is_some_and(|(t, _)| *t == target);
                let joined;
                let raw_val = if prop.values.len() > 1 {
                    joined = prop.values.join(", ");
                    joined.as_str()
                } else {
                    prop.values.first().map_or("", String::as_str)
                };
                let key_label = display_key_label(prop.kind, &prop.key);
                let display = if is_editing {
                    format!("{key_label}: {}", editing.map_or("", |(_, buf)| buf))
                } else if raw_val.is_empty() {
                    mochi_i18n::message("ui.properties_header.unset_value", &[("key", key_label)])
                } else {
                    format!("{key_label}: {raw_val}")
                };
                let text_w = (measure(&display, TextStyle::Tiny) + 16.0).clamp(72.0, 260.0);
                let search_val = prop.values.first().map_or("", String::as_str);
                let search_w = if search_val.is_empty() { 0.0 } else { 18.0 };
                let del_w = 18.0;
                let total_w = if is_editing {
                    (text_w + 28.0).max(120.0)
                } else {
                    text_w + search_w + del_w
                };
                let chip = place_chip(total_w, &mut x, &mut y);
                if is_editing {
                    active_input_rect = Some(chip);
                    hits.push((chip, Hit::Edit(target)));
                } else {
                    let edit_r = Rect::new(
                        chip.left,
                        chip.top,
                        chip.right - search_w - del_w,
                        chip.bottom,
                    );
                    hits.push((edit_r, Hit::Edit(target)));
                    if search_w > 0.0 {
                        let search_r =
                            Rect::new(edit_r.right, chip.top, edit_r.right + search_w, chip.bottom);
                        hits.push((
                            search_r,
                            Hit::StructuredSearch {
                                query: structured_query_for(prop.kind, &prop.key, search_val),
                            },
                        ));
                    }
                    let del_r = Rect::new(chip.right - del_w, chip.top, chip.right, chip.bottom);
                    hits.push((
                        del_r,
                        Hit::RemoveProperty {
                            key: prop.key.clone(),
                        },
                    ));
                }
            }
        }
    }

    if let Some((EditTarget::NewProperty, buf)) = editing {
        let txt = format!(
            "{}{buf}",
            mochi_i18n::text("ui.properties_header.new_property_prefix")
        );
        let w = (measure(&txt, TextStyle::Tiny) + 36.0).max(140.0);
        let chip = place_chip(w, &mut x, &mut y);
        active_input_rect = Some(chip);
        hits.push((chip, Hit::Edit(EditTarget::NewProperty)));
    }

    let bottom = if props.is_empty() && active_input_rect.is_none() {
        start_y + HEADER_H + BOTTOM_PAD
    } else {
        y + ROW_H + BOTTOM_PAD
    };
    let extra = (bottom - start_y).max(HEADER_H + BOTTOM_PAD);

    Layout {
        bounds: Rect::new(left, start_y, left + content_w, bottom),
        hits,
        active_input_rect,
        extra_height: extra,
    }
}

pub fn paint(
    list: &mut DrawList,
    area: Rect,
    scroll: f32,
    source: &str,
    body_start: usize,
    raw_source: bool,
    state: PaintState<'_>,
    p: &Palette,
) -> Layout {
    let layout = compute_layout(
        area,
        scroll,
        source,
        body_start,
        raw_source,
        state.collapsed,
        state.editing,
    );
    if raw_source || layout.hits.is_empty() {
        return layout;
    }

    list.push_clip(area);

    if body_start == 0 {
        let (btn, hit) = &layout.hits[0];
        let hovered = state.hover == Some(hit);
        if hovered {
            list.rounded_rect(*btn, theme::RADIUS_SMALL, p.hover_background());
            list.rounded_border(*btn, theme::RADIUS_SMALL, p.border_strong());
        }
        let icon_r = Rect::from_size(btn.left + 4.0, btn.top + 3.0, 14.0, 14.0);
        list.icon_centered(
            icon_r,
            Icon::PLUS,
            11.0,
            if hovered { p.foreground } else { p.muted },
        );
        list.text_aligned(
            Rect::new(btn.left + 18.0, btn.top, btn.right - 4.0, btn.bottom),
            mochi_i18n::text("ui.properties.add"),
            TextStyle::Tiny,
            if hovered { p.foreground } else { p.muted },
            Align::Leading,
        );
        list.pop_clip();
        return layout;
    }

    let props = parse_frontmatter(source, body_start);

    // 顶部栏
    for (rect, hit) in &layout.hits {
        let hovered = state.hover == Some(hit);
        match hit {
            Hit::ToggleCollapse => {
                if hovered {
                    list.rounded_rect(*rect, theme::RADIUS_SMALL, p.hover_background());
                }
                let chev = if state.collapsed {
                    Icon::CHEVRON_RIGHT
                } else {
                    Icon::CHEVRON_DOWN
                };
                list.icon_centered(
                    Rect::from_size(rect.left + 2.0, rect.top + 4.0, 16.0, 16.0),
                    chev,
                    12.0,
                    p.muted,
                );
                let title = format!(
                    "{} ({})",
                    mochi_i18n::text("ui.properties.header"),
                    props.len()
                );
                list.text(
                    Rect::new(rect.left + 20.0, rect.top + 2.0, rect.right, rect.bottom),
                    title,
                    TextStyle::Caption,
                    p.muted,
                );
                if state.collapsed && !props.is_empty() {
                    let summary = compact_summary(&props);
                    let sum_left = rect.right + 8.0;
                    let sum_right = layout
                        .hits
                        .iter()
                        .find_map(|(r, h)| {
                            matches!(h, Hit::AddPropertyMenu).then_some(r.left - 8.0)
                        })
                        .unwrap_or(layout.bounds.right);
                    if sum_right > sum_left + 24.0 {
                        list.text(
                            Rect::new(sum_left, rect.top + 3.0, sum_right, rect.bottom),
                            ellipsize(&summary, TextStyle::Tiny, sum_right - sum_left),
                            TextStyle::Tiny,
                            p.muted,
                        );
                    }
                }
            }
            Hit::AddPropertyMenu => {
                list.rounded_rect(
                    *rect,
                    theme::RADIUS_SMALL,
                    if hovered {
                        p.hover_background()
                    } else {
                        p.surface
                    },
                );
                list.rounded_border(*rect, theme::RADIUS_SMALL, p.border);
                list.icon_centered(
                    Rect::from_size(rect.left + 4.0, rect.top + 3.0, 14.0, 14.0),
                    Icon::PLUS,
                    11.0,
                    p.foreground,
                );
                list.text(
                    Rect::new(
                        rect.left + 19.0,
                        rect.top + 1.0,
                        rect.right - 4.0,
                        rect.bottom,
                    ),
                    mochi_i18n::text("ui.properties.add"),
                    TextStyle::Tiny,
                    p.foreground,
                );
            }
            Hit::Edit(target) => {
                let is_editing = state.editing.is_some_and(|(t, _)| t == target);
                let (chip_full, text, accent_tint) =
                    describe_edit_chip(target, &props, state.editing, *rect);
                if is_editing {
                    list.rounded_rect(chip_full, theme::RADIUS_SMALL, p.surface_elevated);
                    list.rounded_border(chip_full, theme::RADIUS_SMALL, p.accent);
                    let raw_buf = state.editing.map_or("", |(_, b)| b);
                    let prefix = edit_chip_prefix(target);
                    let prefix_x = chip_full.left + 6.0 + measure(&prefix, TextStyle::Tiny);
                    if let Some((sa, sb)) = state.editing_selection {
                        let a = floor_char_boundary(raw_buf, sa);
                        let b = floor_char_boundary(raw_buf, sb);
                        if a < b {
                            let sx0 = (prefix_x + measure(&raw_buf[..a], TextStyle::Tiny))
                                .clamp(chip_full.left + 4.0, chip_full.right - 4.0);
                            let sx1 = (prefix_x + measure(&raw_buf[..b], TextStyle::Tiny))
                                .clamp(sx0, chip_full.right - 4.0);
                            if sx1 > sx0 {
                                list.rect_alpha(
                                    Rect::new(
                                        sx0,
                                        chip_full.top + 4.0,
                                        sx1,
                                        chip_full.bottom - 4.0,
                                    ),
                                    p.accent,
                                    0.24,
                                );
                            }
                        }
                    }
                    let tx_r = Rect::new(
                        chip_full.left + 6.0,
                        chip_full.top + 3.0,
                        chip_full.right - 6.0,
                        chip_full.bottom,
                    );
                    list.text(tx_r, &text, TextStyle::Tiny, p.foreground);
                    let c_off = floor_char_boundary(raw_buf, state.editing_cursor);
                    let cw = measure(&raw_buf[..c_off], TextStyle::Tiny);
                    let cx = (prefix_x + cw).clamp(chip_full.left + 4.0, chip_full.right - 4.0);
                    list.caret(
                        Rect::new(cx, chip_full.top + 5.0, cx + 1.5, chip_full.bottom - 5.0),
                        p.accent,
                    );
                } else {
                    let bg = if hovered {
                        p.hover_background()
                    } else if accent_tint {
                        p.accent_subtle()
                    } else {
                        theme::mix(p.foreground, p.surface, 0.04)
                    };
                    list.rounded_rect(chip_full, theme::RADIUS_SMALL, bg);
                    list.rounded_border(
                        chip_full,
                        theme::RADIUS_SMALL,
                        if accent_tint {
                            p.selection_border()
                        } else {
                            p.border
                        },
                    );
                    list.text(
                        Rect::new(
                            rect.left + 6.0,
                            rect.top + 3.0,
                            rect.right - 2.0,
                            rect.bottom,
                        ),
                        ellipsize(&text, TextStyle::Tiny, rect.width() - 8.0),
                        TextStyle::Tiny,
                        if matches!(target, EditTarget::NewListItem { .. }) {
                            p.muted
                        } else if accent_tint {
                            p.accent_text()
                        } else {
                            p.foreground
                        },
                    );
                }
            }
            Hit::StructuredSearch { .. } => {
                if hovered {
                    list.rounded_rect(*rect, theme::RADIUS_SMALL, p.hover_background());
                }
                list.icon_centered(
                    *rect,
                    Icon::SEARCH,
                    10.5,
                    if hovered { p.accent_text() } else { p.muted },
                );
            }
            Hit::RemoveListItem { .. } | Hit::RemoveProperty { .. } => {
                if hovered {
                    list.rounded_rect(*rect, theme::RADIUS_SMALL, p.hover_background());
                }
                list.icon_centered(
                    *rect,
                    Icon::X,
                    10.5,
                    if hovered { p.danger } else { p.muted },
                );
            }
            Hit::InitFrontmatter => {}
        }
    }

    list.hline(
        layout.bounds.left,
        layout.bounds.right,
        layout.bounds.bottom - 4.0,
        p.border,
    );
    list.pop_clip();
    layout
}

pub fn edit_chip_prefix(target: &EditTarget) -> String {
    match target {
        EditTarget::Scalar { key } => {
            format!("{}: ", display_key_label(PropKind::classify(key), key))
        }
        EditTarget::ListItem { key, .. } | EditTarget::NewListItem { key } => {
            if PropKind::classify(key) == PropKind::Tags {
                "#".to_owned()
            } else {
                mochi_i18n::text("ui.properties_header.alias_prefix").to_owned()
            }
        }
        EditTarget::NewProperty => {
            mochi_i18n::text("ui.properties_header.new_property_prefix").to_owned()
        }
    }
}

pub fn edit_chip_prefix_width(target: &EditTarget) -> f32 {
    measure(&edit_chip_prefix(target), TextStyle::Tiny)
}

fn floor_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn describe_edit_chip(
    target: &EditTarget,
    props: &[Property],
    editing: Option<(&EditTarget, &str)>,
    edit_rect: Rect,
) -> (Rect, String, bool) {
    if let Some((et, buf)) = editing {
        if et == target {
            let txt = format!("{}{buf}", edit_chip_prefix(target));
            return (edit_rect, txt, true);
        }
    }
    match target {
        EditTarget::ListItem { key, index } => {
            let kind = PropKind::classify(key);
            let val = props
                .iter()
                .find(|p| p.key == *key)
                .and_then(|p| p.values.get(*index))
                .map_or("", String::as_str);
            let txt = if kind == PropKind::Tags {
                format!("#{val}")
            } else {
                format!(
                    "{}{val}",
                    mochi_i18n::text("ui.properties_header.alias_prefix")
                )
            };
            let full = Rect::new(
                edit_rect.left,
                edit_rect.top,
                edit_rect.right + 36.0,
                edit_rect.bottom,
            );
            (full, txt, kind == PropKind::Tags)
        }
        EditTarget::NewListItem { key } => {
            let txt = if PropKind::classify(key) == PropKind::Tags {
                mochi_i18n::text("ui.properties_header.add_tag").to_owned()
            } else {
                mochi_i18n::text("ui.properties_header.add_alias").to_owned()
            };
            (edit_rect, txt, false)
        }
        EditTarget::Scalar { key } => {
            let kind = PropKind::classify(key);
            let joined;
            let val = if let Some(p) = props.iter().find(|p| p.key == *key) {
                if p.values.len() > 1 {
                    joined = p.values.join(", ");
                    joined.as_str()
                } else {
                    p.values.first().map_or("", String::as_str)
                }
            } else {
                ""
            };
            let has_search = props
                .iter()
                .find(|p| p.key == *key)
                .and_then(|p| p.values.first())
                .is_some_and(|v| !v.is_empty());
            let extra_w = if !has_search { 18.0 } else { 36.0 };
            let full = Rect::new(
                edit_rect.left,
                edit_rect.top,
                edit_rect.right + extra_w,
                edit_rect.bottom,
            );
            let lbl = display_key_label(kind, key);
            let txt = if val.is_empty() {
                mochi_i18n::message("ui.properties_header.unset_value", &[("key", lbl)])
            } else {
                format!("{lbl}: {val}")
            };
            (full, txt, kind == PropKind::Status)
        }
        EditTarget::NewProperty => (
            edit_rect,
            mochi_i18n::text("ui.properties_header.add_property").to_owned(),
            false,
        ),
    }
}

fn display_key_label(kind: PropKind, key: &str) -> String {
    match kind {
        PropKind::Tags => mochi_i18n::text("ui.properties.key.tags").to_owned(),
        PropKind::Aliases => mochi_i18n::text("ui.properties.key.aliases").to_owned(),
        PropKind::Status => mochi_i18n::text("ui.properties.key.status").to_owned(),
        PropKind::Date => mochi_i18n::text("ui.properties.key.date").to_owned(),
        PropKind::Custom => key.to_owned(),
    }
}

fn compact_summary(props: &[Property]) -> String {
    let mut parts = Vec::new();
    for p in props {
        match p.kind {
            PropKind::Tags => {
                for t in p.values.iter().take(3) {
                    parts.push(format!("#{t}"));
                }
            }
            _ => {
                if p.values.len() > 1 {
                    parts.push(format!(
                        "{}: {}",
                        display_key_label(p.kind, &p.key),
                        p.values.join(", ")
                    ));
                } else if let Some(v) = p.values.first() {
                    if !v.is_empty() {
                        parts.push(format!("{}: {v}", display_key_label(p.kind, &p.key)));
                    }
                }
            }
        }
    }
    parts.join(" · ")
}

fn clean_yaml_scalar(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s[1..s.len() - 1].replace("\\\"", "\"")
    } else {
        s.to_owned()
    }
}

fn format_yaml_scalar(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() {
        return String::new();
    }
    if s.starts_with('#')
        || s.contains(':')
        || s.contains('[')
        || s.contains(']')
        || s.contains(',')
    {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        s.to_owned()
    }
}

pub fn serialize_frontmatter(props: &[Property]) -> String {
    if props.is_empty() {
        return String::new();
    }
    let mut out = String::from("---\n");
    for p in props {
        let parsed = ParsedProp {
            key: p.key.clone(),
            kind: p.kind,
            is_array: p.kind.is_list() || p.values.len() > 1,
            values: p.values.clone(),
            multiline_list: false,
            item_indent: String::from("  "),
            raw_lines: None,
        };
        serialize_prop_into(&mut out, &parsed, "\n");
    }
    out.push_str("---\n");
    out
}

pub fn ensure_frontmatter(source: &str, body_start: usize, today: &str) -> String {
    if body_start > 0 {
        return source.to_owned();
    }
    let nl = detect_newline(source);
    let doc = FrontmatterDoc {
        entries: vec![
            FmEntry::Prop(ParsedProp {
                key: "tags".to_owned(),
                kind: PropKind::Tags,
                values: Vec::new(),
                is_array: true,
                multiline_list: false,
                item_indent: String::from("  "),
                raw_lines: None,
            }),
            FmEntry::Prop(ParsedProp {
                key: "状态".to_owned(),
                kind: PropKind::Status,
                values: vec!["待复习".to_owned()],
                is_array: false,
                multiline_list: false,
                item_indent: String::from("  "),
                raw_lines: None,
            }),
            FmEntry::Prop(ParsedProp {
                key: "日期".to_owned(),
                kind: PropKind::Date,
                values: vec![today.to_owned()],
                is_array: false,
                multiline_list: false,
                item_indent: String::from("  "),
                raw_lines: None,
            }),
        ],
        closing: "---".to_owned(),
        newline: nl,
        fm_end: 0,
    };
    doc.rebuild(source)
}

pub fn set_scalar(source: &str, body_start: usize, key: &str, value: &str) -> String {
    let mut doc = FrontmatterDoc::parse(source, body_start);
    let kind = PropKind::classify(key);
    let v = value.trim();
    let parse_scalar_or_array = |was_array: bool| -> (Vec<String>, bool) {
        if v.starts_with('[') && v.ends_with(']') {
            (split_flow_list(&v[1..v.len() - 1]), true)
        } else if was_array && v.contains(',') {
            (split_flow_list(v), true)
        } else {
            (vec![v.to_owned()], was_array)
        }
    };
    if let Some(FmEntry::Prop(p)) = doc.entries.iter_mut().find(|e| match e {
        FmEntry::Prop(p) => p.key == key || (kind != PropKind::Custom && p.kind == kind),
        _ => false,
    }) {
        let (vals, is_arr) = parse_scalar_or_array(p.is_array);
        p.values = vals;
        p.is_array = is_arr;
        p.raw_lines = None;
    } else {
        let (vals, is_arr) = parse_scalar_or_array(kind.is_list());
        doc.entries.push(FmEntry::Prop(ParsedProp {
            key: key.trim().to_owned(),
            kind,
            values: vals,
            is_array: is_arr,
            multiline_list: false,
            item_indent: String::from("  "),
            raw_lines: None,
        }));
    }
    doc.rebuild(source)
}

pub fn add_list_item(source: &str, body_start: usize, key: &str, item: &str) -> String {
    let mut doc = FrontmatterDoc::parse(source, body_start);
    let kind = PropKind::classify(key);
    let cleaned = if kind == PropKind::Tags {
        item.trim().trim_start_matches('#').to_owned()
    } else {
        item.trim().to_owned()
    };
    if cleaned.is_empty() {
        return source.to_owned();
    }
    if let Some(FmEntry::Prop(p)) = doc.entries.iter_mut().find(|e| match e {
        FmEntry::Prop(p) => p.key == key || (kind != PropKind::Custom && p.kind == kind),
        _ => false,
    }) {
        if !p.values.contains(&cleaned) {
            p.values.push(cleaned);
            p.is_array = true;
            p.raw_lines = None;
        }
    } else {
        doc.entries.push(FmEntry::Prop(ParsedProp {
            key: key.to_owned(),
            kind,
            values: vec![cleaned],
            is_array: true,
            multiline_list: false,
            item_indent: String::from("  "),
            raw_lines: None,
        }));
    }
    doc.rebuild(source)
}

pub fn update_list_item(
    source: &str,
    body_start: usize,
    key: &str,
    index: usize,
    item: &str,
) -> String {
    let mut doc = FrontmatterDoc::parse(source, body_start);
    let kind = PropKind::classify(key);
    let cleaned = if kind == PropKind::Tags {
        item.trim().trim_start_matches('#').to_owned()
    } else {
        item.trim().to_owned()
    };
    if let Some(FmEntry::Prop(p)) = doc
        .entries
        .iter_mut()
        .find(|e| matches!(e, FmEntry::Prop(p) if p.key == key))
    {
        if index < p.values.len() {
            if cleaned.is_empty() {
                p.values.remove(index);
            } else {
                p.values[index] = cleaned;
            }
            p.is_array = true;
            p.raw_lines = None;
        }
    }
    doc.rebuild(source)
}

pub fn remove_list_item(source: &str, body_start: usize, key: &str, index: usize) -> String {
    let mut doc = FrontmatterDoc::parse(source, body_start);
    if let Some(FmEntry::Prop(p)) = doc
        .entries
        .iter_mut()
        .find(|e| matches!(e, FmEntry::Prop(p) if p.key == key))
    {
        if index < p.values.len() {
            p.values.remove(index);
            p.is_array = true;
            p.raw_lines = None;
        }
    }
    doc.rebuild(source)
}

pub fn remove_property(source: &str, body_start: usize, key: &str) -> String {
    let mut doc = FrontmatterDoc::parse(source, body_start);
    doc.entries.retain(|e| match e {
        FmEntry::Prop(p) => p.key != key,
        FmEntry::Raw { key: Some(k), .. } => k != key,
        FmEntry::Raw { key: None, .. } => true,
    });
    doc.rebuild(source)
}

#[cfg(test)]
mod tests;

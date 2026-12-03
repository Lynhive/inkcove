//! 互动页面的 HTML 解析：初始节点树、脚本清单与少量样式提示。
//!
//! 页面样式不参与排版（界面统一使用墨池主题）；这里只读取两类会影响可读性的信息：
//! 画布的底色（脚本常在深色底上画浅色字），以及用来隐藏元素的 `display: none` 类名。
use std::collections::{BTreeMap, HashMap, HashSet};

use ego_tree::NodeRef;
use scraper::{Html, Node};
use serde::{Deserialize, Serialize};

use super::scene::{parse_color, Paint};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CssLen {
    Px(f32),
    Percent(f32),
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CanvasSizing {
    /// 初始 HTML 标签上的 `width` 属性（不受后续脚本 `canvas.width = ...` 覆盖）。
    pub attr_width: Option<f32>,
    /// 初始 HTML 标签上的 `height` 属性（不受后续脚本 `canvas.height = ...` 覆盖）。
    pub attr_height: Option<f32>,
    pub css_width: Option<CssLen>,
    pub css_height: Option<f32>,
    pub css_min_height: Option<f32>,
    pub css_max_height: Option<f32>,
    pub flex_fill: bool,
}

impl CanvasSizing {
    /// 画布是否应随视口剩余高度弹性铺满（声明了 `flex > 0` / `height: 100%`，或未声明任何固定高度）。
    pub fn wants_flex_height(&self) -> bool {
        self.flex_fill || (self.attr_height.is_none() && self.css_height.is_none())
    }
}

/// 页面节点：初始化时由宿主生成，之后由脚本端按帧回传。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PageNode {
    #[serde(default)]
    pub i: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub a: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub c: Vec<PageNode>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub h: u8,
}

fn is_zero(v: &u8) -> bool {
    *v == 0
}

impl PageNode {
    pub fn tag(&self) -> &str {
        self.t.as_deref().unwrap_or("")
    }
    pub fn text(&self) -> Option<&str> {
        self.x.as_deref()
    }
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.a.get(name).map(String::as_str)
    }
    pub fn hidden(&self) -> bool {
        self.h != 0
    }
    pub fn has_class(&self, name: &str) -> bool {
        self.attr("class")
            .is_some_and(|c| c.split_whitespace().any(|n| n == name))
    }
    /// 子树全部文字，空白折叠为单个空格。
    pub fn text_content(&self) -> String {
        fn walk(n: &PageNode, out: &mut String) {
            if let Some(t) = n.text() {
                out.push_str(t);
            }
            if !n.hidden() {
                for c in &n.c {
                    walk(c, out);
                }
            }
        }
        let mut out = String::new();
        walk(self, &mut out);
        collapse(&out)
    }
}

pub fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Debug, Clone, PartialEq)]
pub struct Script {
    pub code: String,
    pub src: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Page {
    pub title: String,
    pub body: PageNode,
    pub scripts: Vec<Script>,
    pub stylesheets: Vec<String>,
    pub hidden_classes: Vec<String>,
    /// 初始画布节点的有效底色（自身或最近祖先的背景）。
    pub canvas_backgrounds: HashMap<u32, Paint>,
    /// 初始画布节点的尺寸提示（初始 HTML 属性与 CSS 宽高/flex）。
    pub canvas_sizing: HashMap<u32, CanvasSizing>,
    /// 声明了 `display: flex` 且带正 `gap` 的容器节点编号。
    pub flex_gap_containers: HashSet<u32>,
    pub page_background: Option<Paint>,
}

/// 解析完整文档。脚本与样式从树中移除，按文档顺序单独返回。
pub fn parse(source: &str) -> Page {
    let html = Html::parse_document(source);
    let mut page = Page::default();
    let mut css = String::new();
    collect_head(html.tree.root(), &mut page, &mut css);
    let rules = Rules::parse(&css);
    page.hidden_classes = rules.hidden_classes();
    let body = html
        .tree
        .root()
        .descendants()
        .find(|n| matches!(n.value(), Node::Element(e) if e.name() == "body"));
    let mut next = 1;
    page.body = match body {
        Some(body) => convert(body, &mut next, false).unwrap_or_default(),
        None => PageNode::default(),
    };
    if page.body.t.is_none() {
        page.body.t = Some("body".into());
        page.body.i = next;
    }
    let root_bg = html
        .tree
        .root()
        .descendants()
        .find_map(|n| match n.value() {
            Node::Element(e) if e.name() == "html" => {
                let attrs: BTreeMap<String, String> = e
                    .attrs()
                    .map(|(k, v)| (k.to_ascii_lowercase(), v.to_owned()))
                    .collect();
                rules.background("html", &attrs)
            }
            _ => None,
        });
    let mut backgrounds = HashMap::new();
    let mut sizing = HashMap::new();
    let mut flex_gaps = HashSet::new();
    let body_bg = collect_node_styles(
        &page.body,
        &rules,
        root_bg,
        &mut backgrounds,
        &mut sizing,
        &mut flex_gaps,
    );
    page.page_background = body_bg.or(root_bg);
    page.canvas_backgrounds = backgrounds;
    page.canvas_sizing = sizing;
    page.flex_gap_containers = flex_gaps;
    page
}

/// 片段解析（`innerHTML`）：节点不带编号，由脚本端分配。
pub fn fragment_json(source: &str) -> String {
    let html = Html::parse_fragment(source);
    let root = html
        .tree
        .root()
        .children()
        .find(|n| matches!(n.value(), Node::Element(e) if e.name() == "html"));
    let mut next = 0;
    let nodes: Vec<PageNode> = root
        .map(|r| {
            r.children()
                .filter_map(|c| convert(c, &mut next, false))
                .collect()
        })
        .unwrap_or_default();
    let mut nodes = nodes;
    for n in &mut nodes {
        clear_ids(n);
    }
    serde_json::to_string(&nodes).unwrap_or_else(|_| "[]".into())
}

fn clear_ids(n: &mut PageNode) {
    n.i = 0;
    for c in &mut n.c {
        clear_ids(c);
    }
}

fn collect_head(node: NodeRef<'_, Node>, page: &mut Page, css: &mut String) {
    for n in node.descendants() {
        let Node::Element(e) = n.value() else {
            continue;
        };
        match e.name() {
            "title" if page.title.is_empty() => {
                page.title = collapse(&text_of(n));
            }
            "style" => {
                css.push_str(&text_of(n));
                css.push('\n');
            }
            "link"
                if e.attr("rel")
                    .is_some_and(|r| r.eq_ignore_ascii_case("stylesheet")) =>
            {
                page.stylesheets
                    .push(e.attr("href").unwrap_or_default().to_owned());
            }
            "script" => {
                let kind = e.attr("type").unwrap_or("").trim().to_ascii_lowercase();
                let runnable = kind.is_empty()
                    || kind == "module"
                    || kind.contains("javascript")
                    || kind.contains("ecmascript");
                if runnable {
                    page.scripts.push(Script {
                        code: text_of(n),
                        src: e.attr("src").map(str::to_owned),
                    });
                }
            }
            _ => {}
        }
    }
}

fn text_of(node: NodeRef<'_, Node>) -> String {
    node.descendants()
        .filter_map(|n| match n.value() {
            Node::Text(t) => Some(&*t.text),
            _ => None,
        })
        .collect()
}

const DROPPED: &[&str] = &[
    "script", "style", "template", "noscript", "head", "link", "meta", "title",
];

fn convert(node: NodeRef<'_, Node>, next: &mut u32, pre: bool) -> Option<PageNode> {
    match node.value() {
        Node::Text(t) => {
            let raw: &str = &t.text;
            let text = if pre || !raw.trim().is_empty() {
                raw.to_owned()
            } else if raw.is_empty() {
                return None;
            } else {
                " ".to_owned()
            };
            let i = *next;
            *next += 1;
            Some(PageNode {
                i,
                x: Some(text),
                ..Default::default()
            })
        }
        Node::Element(e) => {
            let name = e.name().to_ascii_lowercase();
            if DROPPED.contains(&name.as_str()) {
                return None;
            }
            let i = *next;
            *next += 1;
            let a = e
                .attrs()
                .map(|(k, v)| (k.to_ascii_lowercase(), v.to_owned()))
                .collect();
            let pre = pre || name == "pre" || name == "textarea";
            let c = node
                .children()
                .filter_map(|c| convert(c, next, pre))
                .collect();
            Some(PageNode {
                i,
                t: Some(name),
                a,
                c,
                ..Default::default()
            })
        }
        _ => None,
    }
}

fn collect_node_styles(
    node: &PageNode,
    rules: &Rules,
    inherited: Option<Paint>,
    backgrounds: &mut HashMap<u32, Paint>,
    sizing: &mut HashMap<u32, CanvasSizing>,
    flex_gaps: &mut HashSet<u32>,
) -> Option<Paint> {
    node.t.as_ref()?;
    let own = rules.background(node.tag(), &node.a);
    let effective = own.or(inherited);
    if node.tag() == "canvas" {
        if let Some(bg) = effective {
            backgrounds.insert(node.i, bg);
        }
        sizing.insert(node.i, rules.canvas_sizing(node));
    } else if rules.is_flex_gap_container(node.tag(), &node.a) {
        flex_gaps.insert(node.i);
    }
    for c in &node.c {
        collect_node_styles(c, rules, effective, backgrounds, sizing, flex_gaps);
    }
    own
}

// ---------- 极简 CSS 读取 ----------

struct Rule {
    selectors: Vec<String>,
    decls: Vec<(String, String)>,
}

struct Rules {
    rules: Vec<Rule>,
    vars: HashMap<String, String>,
}

impl Rules {
    fn parse(css: &str) -> Rules {
        let css = strip_comments(css);
        let mut rules = Vec::new();
        let mut rest = css.as_str();
        while let Some(open) = rest.find('{') {
            let head = rest[..open].trim();
            let Some(close) = matching_brace(rest, open) else {
                break;
            };
            let body = &rest[open + 1..close];
            if !head.starts_with('@') {
                rules.push(Rule {
                    selectors: head.split(',').map(|s| s.trim().to_owned()).collect(),
                    decls: decls(body),
                });
            }
            rest = &rest[close + 1..];
        }
        let mut vars = HashMap::new();
        for rule in &rules {
            if rule
                .selectors
                .iter()
                .any(|s| matches!(s.as_str(), ":root" | "html" | "body" | "*"))
            {
                for (k, v) in &rule.decls {
                    if k.starts_with("--") {
                        vars.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        Rules { rules, vars }
    }

    fn resolve(&self, value: &str) -> String {
        let mut value = value.to_owned();
        for _ in 0..8 {
            let Some(start) = value.find("var(") else {
                break;
            };
            let Some(end) = matching_paren(&value, start + 3) else {
                break;
            };
            let inner = &value[start + 4..end];
            let (name, fallback) = match inner.split_once(',') {
                Some((n, f)) => (n.trim(), Some(f.trim())),
                None => (inner.trim(), None),
            };
            let replacement = self
                .vars
                .get(name)
                .map(String::as_str)
                .or(fallback)
                .unwrap_or("")
                .to_owned();
            value.replace_range(start..=end, &replacement);
        }
        value
    }

    fn hidden_classes(&self) -> Vec<String> {
        let mut out = Vec::new();
        for rule in &self.rules {
            let hides = rule
                .decls
                .iter()
                .any(|(k, v)| k == "display" && v.trim_end_matches("!important").trim() == "none");
            if !hides {
                continue;
            }
            for s in &rule.selectors {
                if let Some(name) = s.strip_prefix('.') {
                    if !name.is_empty()
                        && name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                    {
                        out.push(name.to_owned());
                    }
                }
            }
        }
        out
    }

    /// 元素自身声明的背景色：内联样式优先，其次按选择器特异性与先后。
    fn background(&self, tag: &str, attrs: &BTreeMap<String, String>) -> Option<Paint> {
        if let Some(style) = attrs.get("style") {
            if let Some(bg) = decls(style)
                .iter()
                .rev()
                .find_map(|(k, v)| self.bg_value(k, v))
            {
                return bg;
            }
        }
        let id = attrs.get("id").map(String::as_str);
        let classes: Vec<&str> = attrs
            .get("class")
            .map(|c| c.split_whitespace().collect())
            .unwrap_or_default();
        #[allow(clippy::type_complexity)]
        let mut best: Option<((u32, u32, u32), usize, Option<Paint>)> = None;
        for (index, rule) in self.rules.iter().enumerate() {
            let Some(bg) = rule
                .decls
                .iter()
                .rev()
                .find_map(|(k, v)| self.bg_value(k, v))
            else {
                continue;
            };
            for s in &rule.selectors {
                let Some(spec) = compound_matches(s, tag, id, &classes) else {
                    continue;
                };
                if best
                    .as_ref()
                    .is_none_or(|(b, i, _)| (spec, index) >= (*b, *i))
                {
                    best = Some((spec, index, bg));
                }
            }
        }
        best.and_then(|(_, _, bg)| bg)
    }

    /// `Some(None)` 表示显式透明（继续沿用祖先底色）。
    fn bg_value(&self, key: &str, value: &str) -> Option<Option<Paint>> {
        if key != "background" && key != "background-color" {
            return None;
        }
        let value = self.resolve(value);
        let value = value.trim_end_matches("!important").trim();
        if value == "none" || value == "transparent" {
            return Some(None);
        }
        Some(first_color(value))
    }

    fn matched_decls(&self, tag: &str, attrs: &BTreeMap<String, String>) -> Vec<(String, String)> {
        let id = attrs.get("id").map(String::as_str);
        let classes: Vec<&str> = attrs
            .get("class")
            .map(|c| c.split_whitespace().collect())
            .unwrap_or_default();
        type MatchedRule<'a> = ((u32, u32, u32), usize, &'a [(String, String)]);
        let mut matched: Vec<MatchedRule<'_>> = Vec::new();
        for (index, rule) in self.rules.iter().enumerate() {
            let mut best_spec: Option<(u32, u32, u32)> = None;
            for s in &rule.selectors {
                if let Some(spec) = compound_matches(s, tag, id, &classes) {
                    if best_spec.is_none_or(|b| spec > b) {
                        best_spec = Some(spec);
                    }
                }
            }
            if let Some(spec) = best_spec {
                matched.push((spec, index, &rule.decls));
            }
        }
        matched.sort_by_key(|(spec, index, _)| (*spec, *index));
        let mut out = Vec::new();
        for (_, _, rule_decls) in matched {
            for (k, v) in rule_decls {
                let resolved = self.resolve(v);
                out.push((
                    k.clone(),
                    resolved.trim_end_matches("!important").trim().to_owned(),
                ));
            }
        }
        if let Some(style) = attrs.get("style") {
            for (k, v) in decls(style) {
                let resolved = self.resolve(&v);
                out.push((k, resolved.trim_end_matches("!important").trim().to_owned()));
            }
        }
        out
    }

    fn canvas_sizing(&self, node: &PageNode) -> CanvasSizing {
        let parse_attr = |name: &str| {
            node.attr(name)
                .and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok())
                .filter(|v| v.is_finite() && *v > 0.0)
        };
        let mut sizing = CanvasSizing {
            attr_width: parse_attr("width"),
            attr_height: parse_attr("height"),
            ..Default::default()
        };
        for (k, v) in self.matched_decls(node.tag(), &node.a) {
            let v_lc = v.to_ascii_lowercase();
            match k.as_str() {
                "width" => {
                    if v_lc == "auto" {
                        sizing.css_width = None;
                    } else if let Some(len) = parse_css_len(&v_lc) {
                        sizing.css_width = Some(len);
                    }
                }
                "height" => {
                    if v_lc == "auto" {
                        sizing.css_height = None;
                    } else if let Some(len) = parse_css_len(&v_lc) {
                        match len {
                            CssLen::Percent(p) if p >= 0.8 => {
                                sizing.flex_fill = true;
                                sizing.css_height = None;
                            }
                            CssLen::Px(px) => {
                                sizing.css_height = Some(px);
                                sizing.flex_fill = false;
                            }
                            CssLen::Percent(_) => {}
                        }
                    }
                }
                "min-height" => {
                    if let Some(CssLen::Px(px)) = parse_css_len(&v_lc) {
                        sizing.css_min_height = Some(px);
                    }
                }
                "max-height" => {
                    if let Some(CssLen::Px(px)) = parse_css_len(&v_lc) {
                        sizing.css_max_height = Some(px);
                    }
                }
                "flex" => {
                    if v_lc == "none" {
                        sizing.flex_fill = false;
                    } else if v_lc == "auto" {
                        sizing.flex_fill = true;
                    } else if let Some(first) = v_lc
                        .split_whitespace()
                        .next()
                        .and_then(|t| t.parse::<f32>().ok())
                    {
                        sizing.flex_fill = first > 0.0;
                    }
                }
                "flex-grow" => {
                    if let Ok(grow) = v_lc.parse::<f32>() {
                        sizing.flex_fill = grow > 0.0;
                    }
                }
                _ => {}
            }
        }
        sizing
    }

    fn is_flex_gap_container(&self, tag: &str, attrs: &BTreeMap<String, String>) -> bool {
        let mut is_flex = false;
        let mut has_gap = false;
        for (k, v) in self.matched_decls(tag, attrs) {
            let v_lc = v.to_ascii_lowercase();
            match k.as_str() {
                "display" => {
                    is_flex = matches!(v_lc.as_str(), "flex" | "inline-flex");
                }
                "gap" | "column-gap" => {
                    has_gap = v_lc
                        .split_whitespace()
                        .next()
                        .and_then(parse_css_len)
                        .is_some_and(|len| match len {
                            CssLen::Px(px) => px > 0.5,
                            CssLen::Percent(p) => p > 0.0,
                        });
                }
                _ => {}
            }
        }
        is_flex && has_gap
    }
}

fn parse_css_len(raw: &str) -> Option<CssLen> {
    let s = raw.trim();
    if let Some(pct) = s.strip_suffix('%') {
        let v = pct.trim().parse::<f32>().ok()?;
        return (v.is_finite() && v > 0.0).then(|| CssLen::Percent((v / 100.0).clamp(0.05, 1.0)));
    }
    if let Some(px) = s.strip_suffix("px") {
        let v = px.trim().parse::<f32>().ok()?;
        return (v.is_finite() && v > 0.0).then_some(CssLen::Px(v));
    }
    if let Some(rem) = s.strip_suffix("rem").or_else(|| s.strip_suffix("em")) {
        let v = rem.trim().parse::<f32>().ok()?;
        return (v.is_finite() && v > 0.0).then_some(CssLen::Px(v * 16.0));
    }
    let v = s.parse::<f32>().ok()?;
    (v.is_finite() && v > 0.0).then_some(CssLen::Px(v))
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start + 2..]
            .find("*/")
            .map_or("", |end| &rest[start + 2 + end + 2..]);
    }
    out.push_str(rest);
    out
}

fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, ch) in text[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, ch) in text[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

fn decls(body: &str) -> Vec<(String, String)> {
    body.split(';')
        .filter_map(|d| {
            let (k, v) = d.split_once(':')?;
            Some((k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        })
        .collect()
}

/// 只比较选择器最后一个复合部分；带伪类（如 `:hover`）的选择器不参与。
fn compound_matches(
    selector: &str,
    tag: &str,
    id: Option<&str>,
    classes: &[&str],
) -> Option<(u32, u32, u32)> {
    let last = selector
        .rsplit(|c: char| c.is_whitespace() || c == '>' || c == '+' || c == '~')
        .next()?
        .trim();
    if last.is_empty() || last.contains(':') || last.contains('[') {
        return None;
    }
    let mut spec = (0, 0, 0);
    let mut chars = last;
    let tag_end = chars.find(['#', '.']).unwrap_or(chars.len());
    let want_tag = &chars[..tag_end];
    if !want_tag.is_empty() && want_tag != "*" {
        if !want_tag.eq_ignore_ascii_case(tag) {
            return None;
        }
        spec.2 += 1;
    }
    chars = &chars[tag_end..];
    while !chars.is_empty() {
        let kind = chars.as_bytes()[0];
        let rest = &chars[1..];
        let end = rest.find(['#', '.']).unwrap_or(rest.len());
        let name = &rest[..end];
        match kind {
            b'#' if Some(name) == id => spec.0 += 1,
            b'.' if classes.contains(&name) => spec.1 += 1,
            _ => return None,
        }
        chars = &rest[end..];
    }
    Some(spec)
}

/// 背景简写里的第一个颜色（渐变取首个色标）。
fn first_color(value: &str) -> Option<Paint> {
    let lower = value.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i < lower.len() {
        let rest = &lower[i..];
        for prefix in ["rgba(", "rgb(", "hsla(", "hsl("] {
            if rest.starts_with(prefix) {
                if let Some(end) = rest.find(')') {
                    if let Some((rgb, alpha)) = parse_color(&rest[..=end]) {
                        return Some(Paint { rgb, alpha });
                    }
                }
            }
        }
        if bytes[i] == b'#' {
            let end = rest[1..]
                .find(|c: char| !c.is_ascii_hexdigit())
                .map_or(rest.len(), |e| e + 1);
            if let Some((rgb, alpha)) = parse_color(&rest[..end]) {
                return Some(Paint { rgb, alpha });
            }
        }
        if bytes[i].is_ascii_alphabetic()
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'-')
        {
            let end = rest
                .find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(rest.len());
            if let Some((rgb, alpha)) = parse_color(&rest[..end]).filter(|(_, a)| *a > 0.0) {
                return Some(Paint { rgb, alpha });
            }
        }
        i += rest.chars().next().map_or(1, char::len_utf8);
    }
    None
}

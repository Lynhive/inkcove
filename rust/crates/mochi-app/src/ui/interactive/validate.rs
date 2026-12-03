//! 静态检查：列出页面用到、但互动运行时不支持的功能。
//!
//! 检查只做提示，不阻止运行；完整效果可在浏览器中打开。规则与内置 Skill
//! 「互动演示」的约定一致，改动时两边同步。
use super::page::{Page, PageNode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// 本地化键：`surfaces.interactive.issue.<kind>`。
    pub kind: &'static str,
    pub detail: String,
}

const MAX_ISSUES: usize = 20;

const ELEMENTS: &[&str] = &[
    "svg", "img", "picture", "video", "audio", "iframe", "object", "embed", "textarea", "math",
    "dialog",
];
const INPUTS: &[&str] = &[
    "range", "checkbox", "radio", "button", "submit", "reset", "hidden",
];
const APIS: &[(&str, &str)] = &[
    ("fetch(", "fetch"),
    ("XMLHttpRequest", "XMLHttpRequest"),
    ("WebSocket", "WebSocket"),
    ("EventSource", "EventSource"),
    ("import(", "import()"),
    ("new Worker", "Worker"),
    ("drawImage", "drawImage"),
    ("getImageData", "getImageData"),
    ("putImageData", "putImageData"),
    ("Path2D", "Path2D"),
    ("createPattern", "createPattern"),
    ("new Image", "Image"),
    ("getContext('webgl", "WebGL"),
    ("getContext(\"webgl", "WebGL"),
    ("AudioContext", "AudioContext"),
    ("createElementNS", "createElementNS"),
    ("toDataURL", "toDataURL"),
    (".clip(", "clip"),
];

pub fn check(page: &Page) -> Vec<Issue> {
    let mut out: Vec<Issue> = Vec::new();
    let mut push = |kind: &'static str, detail: String| {
        if out.len() < MAX_ISSUES && !out.iter().any(|i| i.kind == kind && i.detail == detail) {
            out.push(Issue { kind, detail });
        }
    };
    for script in &page.scripts {
        if let Some(src) = &script.src {
            push("external_script", src.clone());
        }
        if has_static_import(&script.code) {
            push("api", "import".into());
        }
        for (needle, name) in APIS {
            if script.code.contains(needle) {
                push("api", (*name).into());
            }
        }
    }
    for href in &page.stylesheets {
        push("stylesheet", href.clone());
    }
    let mut stack: Vec<&PageNode> = vec![&page.body];
    while let Some(node) = stack.pop() {
        let tag = node.tag();
        if ELEMENTS.contains(&tag) {
            push("element", format!("<{tag}>"));
        }
        if tag == "input" {
            let kind = node.attr("type").unwrap_or("text").to_ascii_lowercase();
            if !INPUTS.contains(&kind.as_str()) {
                push("input", format!("<input type=\"{kind}\">"));
            }
        }
        stack.extend(node.c.iter().rev());
    }
    out
}

fn has_static_import(code: &str) -> bool {
    code.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("import ")
            && (line.contains(" from ") || line.contains('\'') || line.contains('"'))
    })
}

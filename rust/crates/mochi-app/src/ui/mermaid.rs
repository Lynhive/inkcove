//! 原生 Mermaid 流程图 / 状态图 / 时序图解析与 Direct2D 绘制（零 WebView 依赖）。

use std::collections::{HashMap, HashSet};

use super::draw::{Align, DrawList, TextStyle};
use super::layout::Rect;
use super::text::{ellipsize, measure};
use super::theme::{self, Palette};

const PAD_X: f32 = 16.0;
const PAD_Y: f32 = 16.0;
const NODE_H: f32 = 34.0;
const NODE_MIN_W: f32 = 84.0;
const NODE_MAX_W: f32 = 220.0;
const RANK_GAP_Y: f32 = 44.0;
const NODE_GAP_X: f32 = 24.0;
const RANK_GAP_X: f32 = 58.0;
const NODE_GAP_Y: f32 = 18.0;
const SEQ_ACTOR_H: f32 = 30.0;
const SEQ_ACTOR_W: f32 = 96.0;
const SEQ_ACTOR_GAP: f32 = 36.0;
const SEQ_STEP_H: f32 = 36.0;

pub fn is_mermaid(lang: &str) -> bool {
    matches!(lang.trim().to_ascii_lowercase().as_str(), "mermaid" | "mmd")
}

pub fn diagram_height(source: &str, width: f32) -> f32 {
    let parsed = parse(source);
    let inner_w = (width - PAD_X * 2.0).max(160.0);
    match parsed {
        Diagram::Empty => 56.0,
        Diagram::Flow(flow) => layout_flow(&flow, inner_w).height + PAD_Y * 2.0,
        Diagram::Sequence(seq) => sequence_height(&seq),
    }
}

pub fn paint(list: &mut DrawList, area: Rect, source: &str, p: &Palette) {
    if area.is_empty() {
        return;
    }
    let dark = theme::is_dark(p);
    let card_bg = theme::mix(
        p.surface_elevated,
        p.background,
        if dark { 0.45 } else { 0.35 },
    );
    list.rect(area, card_bg);
    list.rounded_border(area, 0.0, p.border);
    list.push_clip(area);

    let parsed = parse(source);
    let inner = Rect::new(
        area.left + PAD_X,
        area.top + PAD_Y,
        (area.right - PAD_X).max(area.left + PAD_X + 40.0),
        (area.bottom - PAD_Y).max(area.top + PAD_Y + 24.0),
    );
    match parsed {
        Diagram::Empty => {
            list.text_aligned(
                inner,
                "Mermaid 图表（示例：flowchart LR / A[开始] --> B[完成]）",
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
        }
        Diagram::Flow(flow) => paint_flow(list, inner, &flow, p),
        Diagram::Sequence(seq) => paint_sequence(list, inner, &seq, p),
    }

    list.pop_clip();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    TopDown,
    BottomUp,
    LeftRight,
    RightLeft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NodeShape {
    Rect,
    Round,
    Stadium,
    Diamond,
    Circle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EdgeStyle {
    Solid,
    Dotted,
    Thick,
}

#[derive(Debug, Clone)]
struct FlowNode {
    label: String,
    shape: NodeShape,
    subgraph: Option<usize>,
}

#[derive(Debug, Clone)]
struct Subgraph {
    title: String,
}

#[derive(Debug, Clone)]
struct FlowEdge {
    from: usize,
    to: usize,
    label: String,
    style: EdgeStyle,
    directed: bool,
}

#[derive(Debug, Clone)]
struct FlowDiagram {
    dir: Direction,
    nodes: Vec<FlowNode>,
    edges: Vec<FlowEdge>,
    subgraphs: Vec<Subgraph>,
}

#[derive(Debug, Clone)]
struct SeqActor {
    label: String,
}

#[derive(Debug, Clone)]
enum SeqStep {
    Message {
        from: usize,
        to: usize,
        text: String,
        dashed: bool,
    },
    Note {
        from: usize,
        to: usize,
        text: String,
    },
}

#[derive(Debug, Clone)]
struct SequenceDiagram {
    actors: Vec<SeqActor>,
    steps: Vec<SeqStep>,
}

#[derive(Debug, Clone)]
enum Diagram {
    Empty,
    Flow(FlowDiagram),
    Sequence(SequenceDiagram),
}

fn parse(source: &str) -> Diagram {
    let mut lines = source
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("%%"));
    let Some(header) = lines.next() else {
        return Diagram::Empty;
    };
    let header_lower = header.to_ascii_lowercase();
    if header_lower.starts_with("sequencediagram") {
        let seq = parse_sequence(lines);
        if seq.actors.is_empty() {
            Diagram::Empty
        } else {
            Diagram::Sequence(seq)
        }
    } else if header_lower.starts_with("statediagram") {
        let flow = parse_state(lines);
        if flow.nodes.is_empty() {
            Diagram::Empty
        } else {
            Diagram::Flow(flow)
        }
    } else {
        let dir = parse_flow_direction(header);
        let rest: Vec<&str> =
            if header_lower.starts_with("flowchart") || header_lower.starts_with("graph") {
                lines.collect()
            } else {
                std::iter::once(header).chain(lines).collect()
            };
        let flow = parse_flow(dir, rest.into_iter());
        if flow.nodes.is_empty() {
            Diagram::Empty
        } else {
            Diagram::Flow(flow)
        }
    }
}

fn parse_flow_direction(header: &str) -> Direction {
    let parts: Vec<&str> = header.trim_end_matches(';').split_whitespace().collect();
    if let Some(dir) = parts.get(1) {
        match dir.to_ascii_uppercase().as_str() {
            "LR" => return Direction::LeftRight,
            "RL" => return Direction::RightLeft,
            "BT" => return Direction::BottomUp,
            _ => return Direction::TopDown,
        }
    }
    Direction::TopDown
}

fn parse_flow<'a>(dir: Direction, lines: impl Iterator<Item = &'a str>) -> FlowDiagram {
    let mut dir = dir;
    let mut nodes: Vec<FlowNode> = Vec::new();
    let mut id_map: HashMap<String, usize> = HashMap::new();
    let mut edges: Vec<FlowEdge> = Vec::new();
    let mut subgraphs: Vec<Subgraph> = Vec::new();
    let mut sg_stack: Vec<usize> = Vec::new();

    for raw_line in lines {
        for stmt in raw_line.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let lower = stmt.to_ascii_lowercase();
            if lower.starts_with("classdef ")
                || lower.starts_with("class ")
                || lower.starts_with("style ")
                || lower.starts_with("linkstyle ")
                || lower.starts_with("click ")
            {
                continue;
            }
            if let Some(rest) = lower.strip_prefix("direction ") {
                dir = match rest.trim() {
                    "lr" => Direction::LeftRight,
                    "rl" => Direction::RightLeft,
                    "bt" => Direction::BottomUp,
                    _ => Direction::TopDown,
                };
                continue;
            }
            if lower == "end" {
                sg_stack.pop();
                continue;
            }
            if lower.starts_with("subgraph ") || lower == "subgraph" {
                let raw_title = stmt.get("subgraph".len()..).unwrap_or("").trim();
                let title = extract_subgraph_title(raw_title);
                let idx = subgraphs.len();
                subgraphs.push(Subgraph { title });
                sg_stack.push(idx);
                continue;
            }

            let sg = sg_stack.last().copied();
            parse_flow_statement(stmt, sg, &mut nodes, &mut id_map, &mut edges);
        }
    }

    FlowDiagram {
        dir,
        nodes,
        edges,
        subgraphs,
    }
}

fn extract_subgraph_title(raw: &str) -> String {
    if let (Some(open), Some(close)) = (raw.find('['), raw.rfind(']')) {
        if close > open {
            return unquote(raw[open + 1..close].trim());
        }
    }
    unquote(raw)
}

fn parse_flow_statement(
    stmt: &str,
    sg: Option<usize>,
    nodes: &mut Vec<FlowNode>,
    id_map: &mut HashMap<String, usize>,
    edges: &mut Vec<FlowEdge>,
) {
    let mut rest = stmt.trim();
    let mut prev_node: Option<usize> = None;
    let mut pending_edge: Option<(EdgeStyle, bool, String)> = None;

    while !rest.is_empty() {
        if let Some((node_spec, after_node)) = split_next_edge(rest) {
            let idx = upsert_flow_node(node_spec.trim(), sg, nodes, id_map);
            if let (Some(from), Some((style, directed, label))) = (prev_node, pending_edge.take()) {
                if let Some(to) = idx {
                    edges.push(FlowEdge {
                        from,
                        to,
                        label,
                        style,
                        directed,
                    });
                }
            }
            if idx.is_some() {
                prev_node = idx;
            }
            if let Some((edge_info, next_rest)) = after_node {
                pending_edge = Some(edge_info);
                rest = next_rest.trim();
            } else {
                break;
            }
        } else {
            break;
        }
    }
}

/// 在引号与括号深度为 0 处查找下一个连线操作符，返回 `(左侧节点文本, Option<((线型, 是否有箭头, 标签), 右侧剩余文本)>)`。
#[allow(clippy::type_complexity)]
fn split_next_edge(s: &str) -> Option<(&str, Option<((EdgeStyle, bool, String), &str)>)> {
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut depth: i32 = 0;
    let mut in_quote: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == q {
                in_quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => {
                in_quote = Some(b);
                i += 1;
                continue;
            }
            b'[' | b'(' | b'{' => {
                depth += 1;
                i += 1;
                continue;
            }
            b']' | b')' | b'}' => {
                depth = (depth - 1).max(0);
                i += 1;
                continue;
            }
            _ => {}
        }

        if depth == 0 && i > 0 {
            let tail = &s[i..];
            if let Some((op_len, style, directed, inline_lbl)) = match_edge_operator(tail) {
                let left = &s[..i];
                let mut after = tail[op_len..].trim_start();
                let mut label = inline_lbl;
                if let Some(after_pipe) = after.strip_prefix('|') {
                    if let Some(end_pipe) = after_pipe.find('|') {
                        label = unquote(after_pipe[..end_pipe].trim());
                        after = after_pipe[end_pipe + 1..].trim_start();
                    }
                }
                return Some((left, Some(((style, directed, label), after))));
            }
        }
        i += s[i..].chars().next().map_or(1, char::len_utf8);
    }

    Some((s, None))
}

fn match_edge_operator(tail: &str) -> Option<(usize, EdgeStyle, bool, String)> {
    for (op, style, directed) in [
        ("-.->", EdgeStyle::Dotted, true),
        ("-.-", EdgeStyle::Dotted, false),
        ("==>", EdgeStyle::Thick, true),
        ("===", EdgeStyle::Thick, false),
        ("-->", EdgeStyle::Solid, true),
        ("---", EdgeStyle::Solid, false),
    ] {
        if tail.starts_with(op) {
            return Some((op.len(), style, directed, String::new()));
        }
    }
    // 支持 `-- 文本 -->` 与 `-. 文本 .->` 与 `== 文本 ==>`
    if let Some(rest) = tail.strip_prefix("-- ") {
        if let Some(end) = rest.find("-->") {
            let lbl = unquote(rest[..end].trim());
            return Some((3 + end + 3, EdgeStyle::Solid, true, lbl));
        }
    }
    if let Some(rest) = tail.strip_prefix("-. ") {
        if let Some(end) = rest.find(".->") {
            let lbl = unquote(rest[..end].trim());
            return Some((3 + end + 3, EdgeStyle::Dotted, true, lbl));
        }
    }
    if let Some(rest) = tail.strip_prefix("== ") {
        if let Some(end) = rest.find("==>") {
            let lbl = unquote(rest[..end].trim());
            return Some((3 + end + 3, EdgeStyle::Thick, true, lbl));
        }
    }
    None
}

fn upsert_flow_node(
    spec: &str,
    sg: Option<usize>,
    nodes: &mut Vec<FlowNode>,
    id_map: &mut HashMap<String, usize>,
) -> Option<usize> {
    let spec = spec.trim();
    if spec.is_empty() {
        return None;
    }
    // 剥离 `:::className`
    let spec = spec.split(":::").next().unwrap_or(spec).trim();
    let (id, parsed_label, parsed_shape) = parse_node_spec(spec);
    if id.is_empty() {
        return None;
    }
    if let Some(&idx) = id_map.get(&id) {
        if let Some(lbl) = parsed_label {
            nodes[idx].label = lbl;
        }
        if let Some(sh) = parsed_shape {
            nodes[idx].shape = sh;
        }
        if nodes[idx].subgraph.is_none() && sg.is_some() {
            nodes[idx].subgraph = sg;
        }
        Some(idx)
    } else {
        let idx = nodes.len();
        nodes.push(FlowNode {
            label: parsed_label.unwrap_or_else(|| id.clone()),
            shape: parsed_shape.unwrap_or(NodeShape::Rect),
            subgraph: sg,
        });
        id_map.insert(id, idx);
        Some(idx)
    }
}

fn parse_node_spec(spec: &str) -> (String, Option<String>, Option<NodeShape>) {
    if spec == "[*]" {
        return (
            "[*]".to_owned(),
            Some("●".to_owned()),
            Some(NodeShape::Circle),
        );
    }
    let delim_pos = spec.find(['[', '(', '{']);
    let Some(pos) = delim_pos else {
        return (unquote(spec), None, None);
    };
    let id = spec[..pos].trim().to_owned();
    let tail = spec[pos..].trim();
    let (inner, shape) = if let Some(s) = tail.strip_prefix("([").and_then(|s| s.strip_suffix("])"))
    {
        (s, NodeShape::Stadium)
    } else if let Some(s) = tail.strip_prefix("((").and_then(|s| s.strip_suffix("))")) {
        (s, NodeShape::Circle)
    } else if let Some(s) = tail.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        (s, NodeShape::Rect)
    } else if let Some(s) = tail.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        (s, NodeShape::Round)
    } else if let Some(s) = tail.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        (s, NodeShape::Diamond)
    } else {
        return (unquote(spec), None, None);
    };
    let label = unquote(inner.trim())
        .replace("<br/>", " ")
        .replace("<br>", " ");
    let final_id = if id.is_empty() { label.clone() } else { id };
    (final_id, Some(label), Some(shape))
}

fn parse_state<'a>(lines: impl Iterator<Item = &'a str>) -> FlowDiagram {
    let mut nodes: Vec<FlowNode> = Vec::new();
    let mut id_map: HashMap<String, usize> = HashMap::new();
    let mut edges: Vec<FlowEdge> = Vec::new();
    let mut dir = Direction::TopDown;
    let mut start_counter = 0usize;

    for raw in lines {
        let stmt = raw.trim_end_matches(';').trim();
        let lower = stmt.to_ascii_lowercase();
        if lower.starts_with("direction ") {
            if lower.ends_with("lr") {
                dir = Direction::LeftRight;
            }
            continue;
        }
        if lower == "}" || lower.starts_with("note ") {
            continue;
        }
        if let Some(arrow) = stmt.find("-->") {
            let left_raw = stmt[..arrow].trim();
            let right_part = stmt[arrow + 3..].trim();
            let (right_raw, label) = match right_part.split_once(':') {
                Some((r, l)) => (r.trim(), unquote(l.trim())),
                None => (right_part, String::new()),
            };
            let from_id = if left_raw == "[*]" {
                start_counter += 1;
                format!("__start_{start_counter}")
            } else {
                left_raw.to_owned()
            };
            let to_id = if right_raw == "[*]" {
                start_counter += 1;
                format!("__end_{start_counter}")
            } else {
                right_raw.to_owned()
            };
            let from = ensure_state_node(&from_id, left_raw == "[*]", &mut nodes, &mut id_map);
            let to = ensure_state_node(&to_id, right_raw == "[*]", &mut nodes, &mut id_map);
            edges.push(FlowEdge {
                from,
                to,
                label,
                style: EdgeStyle::Solid,
                directed: true,
            });
        } else if let Some(rest) = stmt.strip_prefix("state ") {
            if let Some((lbl, id_part)) = rest.rsplit_once(" as ") {
                let id = id_part.trim().trim_end_matches('{').trim();
                let idx = ensure_state_node(id, false, &mut nodes, &mut id_map);
                nodes[idx].label = unquote(lbl.trim());
            }
        }
    }

    FlowDiagram {
        dir,
        nodes,
        edges,
        subgraphs: Vec::new(),
    }
}

fn ensure_state_node(
    id: &str,
    terminal: bool,
    nodes: &mut Vec<FlowNode>,
    id_map: &mut HashMap<String, usize>,
) -> usize {
    if let Some(&idx) = id_map.get(id) {
        return idx;
    }
    let idx = nodes.len();
    nodes.push(FlowNode {
        label: if terminal {
            "●".to_owned()
        } else {
            unquote(id)
        },
        shape: if terminal {
            NodeShape::Circle
        } else {
            NodeShape::Round
        },
        subgraph: None,
    });
    id_map.insert(id.to_owned(), idx);
    idx
}

fn parse_sequence<'a>(lines: impl Iterator<Item = &'a str>) -> SequenceDiagram {
    let mut actors: Vec<SeqActor> = Vec::new();
    let mut id_map: HashMap<String, usize> = HashMap::new();
    let mut steps: Vec<SeqStep> = Vec::new();

    for raw in lines {
        let stmt = raw.trim();
        let lower = stmt.to_ascii_lowercase();
        if lower.starts_with("participant ") || lower.starts_with("actor ") {
            let rest = stmt.split_once(' ').map_or("", |(_, r)| r.trim());
            let (id, label) = match rest.split_once(" as ") {
                Some((i, l)) => (i.trim(), unquote(l.trim())),
                None => (rest, unquote(rest)),
            };
            if !id.is_empty() && !id_map.contains_key(id) {
                let idx = actors.len();
                actors.push(SeqActor { label });
                id_map.insert(id.to_owned(), idx);
            }
            continue;
        }
        if lower.starts_with("note ") {
            if let Some((head, body)) = stmt.split_once(':') {
                let target_part = head
                    .split_once(" of ")
                    .or_else(|| head.split_once(" over "))
                    .map_or("", |(_, t)| t.trim());
                let mut parts = target_part.split(',').map(str::trim);
                let a1 = parts.next().unwrap_or("");
                let a2 = parts.next().unwrap_or(a1);
                if !a1.is_empty() {
                    let from = ensure_actor(a1, &mut actors, &mut id_map);
                    let to = ensure_actor(a2, &mut actors, &mut id_map);
                    steps.push(SeqStep::Note {
                        from: from.min(to),
                        to: from.max(to),
                        text: unquote(body.trim()),
                    });
                }
            }
            continue;
        }
        for (op, dashed) in [("-->>", true), ("->>", false), ("-->", true), ("->", false)] {
            if let Some((left, right_and_msg)) = stmt.split_once(op) {
                let (right, msg) = match right_and_msg.split_once(':') {
                    Some((r, m)) => (r.trim().trim_start_matches(['+', '-']), m.trim()),
                    None => (right_and_msg.trim(), ""),
                };
                let left = left.trim();
                if !left.is_empty() && !right.is_empty() {
                    let from = ensure_actor(left, &mut actors, &mut id_map);
                    let to = ensure_actor(right, &mut actors, &mut id_map);
                    steps.push(SeqStep::Message {
                        from,
                        to,
                        text: unquote(msg),
                        dashed,
                    });
                }
                break;
            }
        }
    }

    SequenceDiagram { actors, steps }
}

fn ensure_actor(
    id: &str,
    actors: &mut Vec<SeqActor>,
    id_map: &mut HashMap<String, usize>,
) -> usize {
    if let Some(&idx) = id_map.get(id) {
        return idx;
    }
    let idx = actors.len();
    actors.push(SeqActor { label: unquote(id) });
    id_map.insert(id.to_owned(), idx);
    idx
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s[1..s.len() - 1].to_owned()
    } else {
        s.to_owned()
    }
}

struct FlowLayout {
    rects: Vec<Rect>,
    subgraph_rects: Vec<(usize, Rect)>,
    height: f32,
}

fn layout_flow(flow: &FlowDiagram, width: f32) -> FlowLayout {
    let n = flow.nodes.len();
    if n == 0 {
        return FlowLayout {
            rects: Vec::new(),
            subgraph_rects: Vec::new(),
            height: 40.0,
        };
    }

    let mut indegree = vec![0usize; n];
    let mut adj = vec![Vec::new(); n];
    let mut preds = vec![Vec::new(); n];
    for e in &flow.edges {
        if e.from != e.to {
            adj[e.from].push(e.to);
            preds[e.to].push(e.from);
            indegree[e.to] += 1;
        }
    }

    // 分层（带环安全上限）
    let mut rank = vec![0usize; n];
    let mut visited = HashSet::new();
    let mut queue: Vec<usize> = (0..n).filter(|&i| indegree[i] == 0).collect();
    if queue.is_empty() {
        queue.push(0);
    }
    let mut head = 0;
    while head < queue.len() {
        let u = queue[head];
        head += 1;
        visited.insert(u);
        for &v in &adj[u] {
            if rank[v] < rank[u] + 1 && rank[u] + 1 < n {
                rank[v] = rank[u] + 1;
            }
            if indegree[v] > 0 {
                indegree[v] -= 1;
                if indegree[v] == 0 {
                    queue.push(v);
                }
            }
        }
    }
    for i in 0..n {
        if !visited.contains(&i) {
            let max_pred = preds[i].iter().map(|&p| rank[p] + 1).max().unwrap_or(0);
            rank[i] = max_pred.min(n.saturating_sub(1));
        }
    }

    let max_rank = rank.iter().copied().max().unwrap_or(0);
    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); max_rank + 1];
    for (idx, &r) in rank.iter().enumerate() {
        layers[r].push(idx);
    }
    // 重心排序减少交叉
    let mut order_in_layer = vec![0usize; n];
    for layer in &mut layers {
        layer.sort_by(|&a, &b| {
            let ba = barycenter(&preds[a], &order_in_layer, a);
            let bb = barycenter(&preds[b], &order_in_layer, b);
            ba.partial_cmp(&bb).unwrap_or(std::cmp::Ordering::Equal)
        });
        for (pos, &node) in layer.iter().enumerate() {
            order_in_layer[node] = pos;
        }
    }

    if matches!(flow.dir, Direction::BottomUp | Direction::RightLeft) {
        layers.reverse();
    }

    let node_widths: Vec<f32> = flow
        .nodes
        .iter()
        .map(|nd| match nd.shape {
            NodeShape::Circle if nd.label == "●" => 24.0,
            NodeShape::Circle => (measure(&nd.label, TextStyle::Caption) + 24.0).clamp(38.0, 96.0),
            NodeShape::Diamond => {
                (measure(&nd.label, TextStyle::Caption) + 42.0).clamp(96.0, NODE_MAX_W)
            }
            _ => (measure(&nd.label, TextStyle::Caption) + 28.0).clamp(NODE_MIN_W, NODE_MAX_W),
        })
        .collect();
    let node_heights: Vec<f32> = flow
        .nodes
        .iter()
        .map(|nd| match nd.shape {
            NodeShape::Circle if nd.label == "●" => 24.0,
            NodeShape::Diamond => 42.0,
            _ => NODE_H,
        })
        .collect();

    let mut rects = vec![Rect::ZERO; n];
    let has_subgraphs = !flow.subgraphs.is_empty();
    let top_pad = if has_subgraphs { 22.0 } else { 4.0 };

    let total_height = match flow.dir {
        Direction::TopDown | Direction::BottomUp => {
            let mut y = top_pad;
            for (li, layer) in layers.iter().enumerate() {
                if layer.is_empty() {
                    continue;
                }
                // 按宽度自动拆分子行，避免宽层溢出
                let mut rows: Vec<Vec<usize>> = Vec::new();
                let mut cur_row: Vec<usize> = Vec::new();
                let mut cur_w = 0.0f32;
                for &idx in layer {
                    let nw = node_widths[idx];
                    let add = if cur_row.is_empty() {
                        nw
                    } else {
                        NODE_GAP_X + nw
                    };
                    if !cur_row.is_empty() && cur_w + add > width {
                        rows.push(cur_row);
                        cur_row = vec![idx];
                        cur_w = nw;
                    } else {
                        cur_row.push(idx);
                        cur_w += add;
                    }
                }
                if !cur_row.is_empty() {
                    rows.push(cur_row);
                }
                for (ri, row) in rows.iter().enumerate() {
                    let row_h = row
                        .iter()
                        .map(|&idx| node_heights[idx])
                        .fold(NODE_H, f32::max);
                    let row_w: f32 = row.iter().map(|&idx| node_widths[idx]).sum::<f32>()
                        + NODE_GAP_X * row.len().saturating_sub(1) as f32;
                    let mut x = ((width - row_w) * 0.5).max(0.0);
                    for &idx in row {
                        let nw = node_widths[idx].min(width);
                        let nh = node_heights[idx];
                        let ny = y + (row_h - nh) * 0.5;
                        rects[idx] = Rect::from_size(x, ny, nw, nh);
                        x += nw + NODE_GAP_X;
                    }
                    y += row_h;
                    if ri + 1 < rows.len() {
                        y += 16.0;
                    }
                }
                if li + 1 < layers.len() {
                    y += RANK_GAP_Y;
                }
            }
            y + 4.0
        }
        Direction::LeftRight | Direction::RightLeft => {
            let col_widths: Vec<f32> = layers
                .iter()
                .map(|layer| {
                    layer
                        .iter()
                        .map(|&idx| node_widths[idx])
                        .fold(NODE_MIN_W, f32::max)
                })
                .collect();
            let raw_total_w: f32 =
                col_widths.iter().sum::<f32>() + RANK_GAP_X * layers.len().saturating_sub(1) as f32;
            let scale = if raw_total_w > width && raw_total_w > 1.0 {
                (width / raw_total_w).clamp(0.55, 1.0)
            } else {
                1.0
            };
            let max_col_h = layers
                .iter()
                .map(|layer| {
                    layer.iter().map(|&idx| node_heights[idx]).sum::<f32>()
                        + NODE_GAP_Y * layer.len().saturating_sub(1) as f32
                })
                .fold(NODE_H, f32::max);
            let total_w = raw_total_w * scale;
            let mut x = ((width - total_w) * 0.5).max(0.0);
            for (li, layer) in layers.iter().enumerate() {
                let cw = col_widths[li] * scale;
                let col_h = layer.iter().map(|&idx| node_heights[idx]).sum::<f32>()
                    + NODE_GAP_Y * layer.len().saturating_sub(1) as f32;
                let mut y = top_pad + (max_col_h - col_h) * 0.5;
                for &idx in layer {
                    let nw = (node_widths[idx] * scale).max(52.0).min(cw);
                    let nh = node_heights[idx];
                    let nx = x + (cw - nw) * 0.5;
                    rects[idx] = Rect::from_size(nx, y, nw, nh);
                    y += nh + NODE_GAP_Y;
                }
                x += cw + RANK_GAP_X * scale;
            }
            top_pad + max_col_h + 8.0
        }
    };

    let mut subgraph_rects = Vec::new();
    for (sgi, _) in flow.subgraphs.iter().enumerate() {
        let mut bounds: Option<Rect> = None;
        for (idx, nd) in flow.nodes.iter().enumerate() {
            if nd.subgraph == Some(sgi) && !rects[idx].is_empty() {
                bounds = Some(match bounds {
                    None => rects[idx],
                    Some(b) => Rect::new(
                        b.left.min(rects[idx].left),
                        b.top.min(rects[idx].top),
                        b.right.max(rects[idx].right),
                        b.bottom.max(rects[idx].bottom),
                    ),
                });
            }
        }
        if let Some(b) = bounds {
            subgraph_rects.push((
                sgi,
                Rect::new(
                    (b.left - 10.0).max(0.0),
                    (b.top - 22.0).max(0.0),
                    (b.right + 10.0).min(width),
                    b.bottom + 8.0,
                ),
            ));
        }
    }

    FlowLayout {
        rects,
        subgraph_rects,
        height: total_height.max(48.0),
    }
}

fn barycenter(preds: &[usize], order: &[usize], fallback: usize) -> f32 {
    if preds.is_empty() {
        return fallback as f32;
    }
    preds.iter().map(|&p| order[p] as f32).sum::<f32>() / preds.len() as f32
}

fn paint_flow(list: &mut DrawList, inner: Rect, flow: &FlowDiagram, p: &Palette) {
    let layout = layout_flow(flow, inner.width());
    let ox = inner.left;
    let oy = inner.top;

    // 1. 子图分组框
    for &(sgi, rel) in &layout.subgraph_rects {
        let r = Rect::new(ox + rel.left, oy + rel.top, ox + rel.right, oy + rel.bottom);
        list.rect_alpha(r, p.foreground, 0.03);
        list.rounded_border(r, 0.0, p.border);
        let title = &flow.subgraphs[sgi].title;
        if !title.is_empty() {
            list.text(
                Rect::new(r.left + 6.0, r.top + 2.0, r.right - 6.0, r.top + 20.0),
                ellipsize(title, TextStyle::Tiny, r.width() - 12.0),
                TextStyle::Tiny,
                p.muted,
            );
        }
    }

    // 2. 连线与箭头
    let edge_color = theme::mix(p.foreground, p.muted, 0.45);
    for edge in &flow.edges {
        if edge.from >= layout.rects.len() || edge.to >= layout.rects.len() {
            continue;
        }
        let a = translate(layout.rects[edge.from], ox, oy);
        let b = translate(layout.rects[edge.to], ox, oy);
        if edge.from == edge.to {
            let pts = vec![
                (a.right, a.top + a.height() * 0.35),
                (a.right + 18.0, a.top + a.height() * 0.35),
                (a.right + 18.0, a.top + a.height() * 0.7),
                (a.right, a.top + a.height() * 0.7),
            ];
            list.polyline(pts, edge_color, 1.3);
            if edge.directed {
                draw_arrow(
                    list,
                    (a.right + 10.0, a.top + a.height() * 0.7),
                    (a.right, a.top + a.height() * 0.7),
                    edge_color,
                );
            }
            continue;
        }
        let (from_pt, to_pt) = anchor_points(a, b, flow.dir);
        let stroke_w = match edge.style {
            EdgeStyle::Thick => 2.2,
            EdgeStyle::Solid | EdgeStyle::Dotted => 1.3,
        };
        if edge.style == EdgeStyle::Dotted {
            draw_dotted_segment(list, from_pt, to_pt, edge_color, stroke_w);
        } else {
            list.line_seg(from_pt, to_pt, edge_color, stroke_w);
        }
        if edge.directed {
            draw_arrow(list, from_pt, to_pt, edge_color);
        }
        if !edge.label.is_empty() {
            let mx = (from_pt.0 + to_pt.0) * 0.5;
            let my = (from_pt.1 + to_pt.1) * 0.5;
            let lw = (measure(&edge.label, TextStyle::Tiny) + 10.0).min(140.0);
            let badge = Rect::from_size(mx - lw * 0.5, my - 9.0, lw, 18.0);
            list.rect(badge, p.surface_elevated);
            list.rounded_border(badge, 0.0, p.border);
            list.text_aligned(
                badge,
                ellipsize(&edge.label, TextStyle::Tiny, lw - 6.0),
                TextStyle::Tiny,
                p.foreground,
                Align::Center,
            );
        }
    }

    // 3. 节点图形与标签
    for (idx, nd) in flow.nodes.iter().enumerate() {
        let r = translate(layout.rects[idx], ox, oy);
        if r.is_empty() {
            continue;
        }
        let cx = (r.left + r.right) * 0.5;
        let cy = (r.top + r.bottom) * 0.5;
        match nd.shape {
            NodeShape::Circle if nd.label == "●" => {
                let rad = (r.width().min(r.height()) * 0.35).max(5.0);
                list.circle(cx, cy, rad, p.accent);
                list.shape_border(
                    Rect::new(
                        cx - rad - 3.0,
                        cy - rad - 3.0,
                        cx + rad + 3.0,
                        cy + rad + 3.0,
                    ),
                    true,
                    1.2,
                    p.border_strong(),
                );
            }
            NodeShape::Circle => {
                let rad = r.width().min(r.height()) * 0.5;
                list.circle(cx, cy, rad, p.surface);
                list.shape_border(
                    Rect::new(cx - rad, cy - rad, cx + rad, cy + rad),
                    true,
                    1.2,
                    p.border_strong(),
                );
                paint_node_label(list, r, &nd.label, p);
            }
            NodeShape::Diamond => {
                let inset_w = r.width() * 0.52;
                let inset_h = r.height() * 0.52;
                list.rect(
                    Rect::from_size(cx - inset_w * 0.5, cy - inset_h * 0.5, inset_w, inset_h),
                    p.surface,
                );
                let pts = vec![
                    (cx, r.top),
                    (r.right, cy),
                    (cx, r.bottom),
                    (r.left, cy),
                    (cx, r.top),
                ];
                list.polyline(pts, p.accent, 1.4);
                paint_node_label(list, r, &nd.label, p);
            }
            NodeShape::Stadium => {
                list.rect(r, p.accent_subtle());
                list.rounded_border(r, 0.0, p.accent);
                list.vline(r.left + 3.0, r.top + 3.0, r.bottom - 3.0, p.accent);
                list.vline(r.right - 4.0, r.top + 3.0, r.bottom - 3.0, p.accent);
                paint_node_label(list, r, &nd.label, p);
            }
            NodeShape::Round | NodeShape::Rect => {
                list.rect(r, p.surface);
                list.rounded_border(r, 0.0, p.border_strong());
                if nd.shape == NodeShape::Rect {
                    list.rect(Rect::new(r.left, r.top, r.left + 3.0, r.bottom), p.accent);
                }
                paint_node_label(list, r, &nd.label, p);
            }
        }
    }
}

fn paint_node_label(list: &mut DrawList, r: Rect, label: &str, p: &Palette) {
    let text_rect = Rect::new(r.left + 8.0, r.top, r.right - 8.0, r.bottom);
    list.text_aligned(
        text_rect,
        ellipsize(label, TextStyle::Caption, text_rect.width().max(24.0)),
        TextStyle::Caption,
        p.foreground,
        Align::Center,
    );
}

fn sequence_height(seq: &SequenceDiagram) -> f32 {
    PAD_Y * 2.0 + SEQ_ACTOR_H * 2.0 + 24.0 + seq.steps.len().max(1) as f32 * SEQ_STEP_H
}

fn paint_sequence(list: &mut DrawList, inner: Rect, seq: &SequenceDiagram, p: &Palette) {
    let n = seq.actors.len();
    if n == 0 {
        return;
    }
    let raw_w = n as f32 * SEQ_ACTOR_W + n.saturating_sub(1) as f32 * SEQ_ACTOR_GAP;
    let scale = if raw_w > inner.width() && raw_w > 1.0 {
        (inner.width() / raw_w).clamp(0.5, 1.0)
    } else {
        1.0
    };
    let box_w = (SEQ_ACTOR_W * scale).max(56.0);
    let gap = (SEQ_ACTOR_GAP * scale).max(12.0);
    let total_w = n as f32 * box_w + n.saturating_sub(1) as f32 * gap;
    let start_x = inner.left + ((inner.width() - total_w) * 0.5).max(0.0);

    let top_y = inner.top;
    let bottom_y = top_y + SEQ_ACTOR_H + 16.0 + seq.steps.len().max(1) as f32 * SEQ_STEP_H + 8.0;
    let centers: Vec<f32> = (0..n)
        .map(|i| start_x + i as f32 * (box_w + gap) + box_w * 0.5)
        .collect();

    let line_color = theme::mix(p.foreground, p.muted, 0.45);
    // 生命线与上下参与者框
    for (i, actor) in seq.actors.iter().enumerate() {
        let cx = centers[i];
        draw_dotted_segment(
            list,
            (cx, top_y + SEQ_ACTOR_H),
            (cx, bottom_y),
            p.border_strong(),
            1.0,
        );
        for by in [top_y, bottom_y] {
            let r = Rect::from_size(cx - box_w * 0.5, by, box_w, SEQ_ACTOR_H);
            list.rect(r, p.surface);
            list.rounded_border(r, 0.0, p.border_strong());
            list.rect(Rect::new(r.left, r.top, r.right, r.top + 2.0), p.accent);
            paint_node_label(list, r, &actor.label, p);
        }
    }

    // 消息与备注
    let mut y = top_y + SEQ_ACTOR_H + 22.0;
    for step in &seq.steps {
        match step {
            SeqStep::Message {
                from,
                to,
                text,
                dashed,
            } => {
                let x1 = centers[*from];
                let x2 = centers[*to];
                if from == to {
                    let loop_w = 28.0;
                    let pts = vec![
                        (x1, y - 4.0),
                        (x1 + loop_w, y - 4.0),
                        (x1 + loop_w, y + 10.0),
                        (x1, y + 10.0),
                    ];
                    list.polyline(pts, line_color, 1.3);
                    draw_arrow(list, (x1 + loop_w, y + 10.0), (x1, y + 10.0), line_color);
                    if !text.is_empty() {
                        list.text(
                            Rect::from_size(x1 + 6.0, y - 20.0, 160.0, 16.0),
                            ellipsize(text, TextStyle::Tiny, 156.0),
                            TextStyle::Tiny,
                            p.foreground,
                        );
                    }
                } else {
                    if *dashed {
                        draw_dotted_segment(list, (x1, y), (x2, y), line_color, 1.3);
                    } else {
                        list.line_seg((x1, y), (x2, y), line_color, 1.3);
                    }
                    draw_arrow(list, (x1, y), (x2, y), line_color);
                    if !text.is_empty() {
                        let left = x1.min(x2) + 4.0;
                        let right = x1.max(x2) - 4.0;
                        let lbl_r = Rect::new(left, y - 18.0, right.max(left + 40.0), y - 2.0);
                        list.text_aligned(
                            lbl_r,
                            ellipsize(text, TextStyle::Tiny, lbl_r.width()),
                            TextStyle::Tiny,
                            p.foreground,
                            Align::Center,
                        );
                    }
                }
            }
            SeqStep::Note { from, to, text } => {
                let left = centers[*from] - box_w * 0.42;
                let right = centers[*to] + box_w * 0.42;
                let nr = Rect::new(left, y - 11.0, right.max(left + 72.0), y + 13.0);
                list.rect(nr, p.accent_subtle());
                list.rounded_border(nr, 0.0, p.accent);
                list.text_aligned(
                    Rect::new(nr.left + 6.0, nr.top, nr.right - 6.0, nr.bottom),
                    ellipsize(text, TextStyle::Tiny, nr.width() - 12.0),
                    TextStyle::Tiny,
                    p.foreground,
                    Align::Center,
                );
            }
        }
        y += SEQ_STEP_H;
    }
}

fn translate(r: Rect, dx: f32, dy: f32) -> Rect {
    Rect::new(r.left + dx, r.top + dy, r.right + dx, r.bottom + dy)
}

fn anchor_points(a: Rect, b: Rect, dir: Direction) -> ((f32, f32), (f32, f32)) {
    let acx = (a.left + a.right) * 0.5;
    let acy = (a.top + a.bottom) * 0.5;
    let bcx = (b.left + b.right) * 0.5;
    let bcy = (b.top + b.bottom) * 0.5;
    match dir {
        Direction::TopDown | Direction::BottomUp => {
            if (acy - bcy).abs() < 8.0 {
                if acx <= bcx {
                    ((a.right, acy), (b.left, bcy))
                } else {
                    ((a.left, acy), (b.right, bcy))
                }
            } else if acy < bcy {
                ((acx, a.bottom), (bcx, b.top))
            } else {
                ((acx, a.top), (bcx, b.bottom))
            }
        }
        Direction::LeftRight | Direction::RightLeft => {
            if (acx - bcx).abs() < 8.0 {
                if acy <= bcy {
                    ((acx, a.bottom), (bcx, b.top))
                } else {
                    ((acx, a.top), (bcx, b.bottom))
                }
            } else if acx < bcx {
                ((a.right, acy), (b.left, bcy))
            } else {
                ((a.left, acy), (b.right, bcy))
            }
        }
    }
}

fn draw_dotted_segment(
    list: &mut DrawList,
    from: (f32, f32),
    to: (f32, f32),
    color: u32,
    width: f32,
) {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1.0 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let dash = 5.0;
    let gap = 4.0;
    let mut t = 0.0;
    while t < len {
        let t_end = (t + dash).min(len);
        list.line_seg(
            (from.0 + ux * t, from.1 + uy * t),
            (from.0 + ux * t_end, from.1 + uy * t_end),
            color,
            width,
        );
        t += dash + gap;
    }
}

fn draw_arrow(list: &mut DrawList, from: (f32, f32), to: (f32, f32), color: u32) {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 2.0 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let size = 6.5;
    let wing = 3.6;
    let bx = to.0 - ux * size;
    let by = to.1 - uy * size;
    let px = -uy * wing;
    let py = ux * wing;
    list.polyline(vec![(bx + px, by + py), to, (bx - px, by - py)], color, 1.4);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_paints_flowchart_and_sequence_diagrams() {
        let p = theme::tokens().palette(false);
        let flow_src = r#"flowchart TD
            subgraph 核心流程
                A[输入 /bg] -->|过滤| B{匹配成功?}
            end
            B -->|Enter| C([插入表格])
            B -.->|Esc| D(退回普通字符)"#;
        let h = diagram_height(flow_src, 640.0);
        assert!(h > 120.0);
        let mut list = DrawList::new();
        paint(&mut list, Rect::from_size(0.0, 0.0, 640.0, h), flow_src, p);
        assert!(list.len() > 12);

        let seq_src = r#"sequenceDiagram
            participant U as 用户
            participant E as 编辑器
            U->>E: 输入 [状态:待复习]
            E-->>U: 返回属性匹配笔记"#;
        let sh = diagram_height(seq_src, 640.0);
        assert!(sh > 100.0);
        let mut seq_list = DrawList::new();
        paint(
            &mut seq_list,
            Rect::from_size(0.0, 0.0, 640.0, sh),
            seq_src,
            p,
        );
        assert!(seq_list.len() > 10);
    }
}

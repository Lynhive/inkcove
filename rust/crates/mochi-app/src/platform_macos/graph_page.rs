//! C-014: the macOS Knowledge Graph page uses the real workspace graph renderer
//! (`ui::workspace_graph`, already shared with Windows) and real document data.
//! Nodes are files, edges are wiki/Markdown links; no fabricated graph data.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::platform_macos::Runtime;
use crate::platform_macos::tabs::PageKind;
use crate::ui::workspace_graph::{Edge, Hit, Node};

const MAX_NODES: usize = 240;
const MAX_READ_BYTES: u64 = 32 * 1024;
const LIB_COLOR: u32 = 0x4A6FA5;

fn normalize_link_stem(raw_target: &str) -> Option<String> {
    let trimmed = raw_target.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("mailto:")
    {
        return None;
    }
    let without_alias = trimmed.split('|').next().unwrap_or(trimmed).trim();
    let without_anchor = without_alias
        .split('#')
        .next()
        .unwrap_or(without_alias)
        .trim();
    if without_anchor.is_empty() {
        return None;
    }
    let base = without_anchor
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(without_anchor)
        .trim_end_matches(".md")
        .trim_end_matches(".mc")
        .trim();
    if base.is_empty() {
        None
    } else {
        Some(base.to_lowercase())
    }
}

fn read_head(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::with_capacity(4096);
    file.by_ref().take(MAX_READ_BYTES).read_to_end(&mut bytes).ok()?;
    while !bytes.is_empty() {
        if let Ok(text) = std::str::from_utf8(&bytes) {
            return Some(text.to_owned());
        }
        bytes.pop();
    }
    Some(String::new())
}

fn looks_like_noise_tag(tag: &str) -> bool {
    let char_count = tag.chars().count();
    if char_count == 0 || char_count > 24 {
        return true;
    }
    if tag.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    if char_count == 1 && tag.is_ascii() {
        return true;
    }
    if matches!(tag.len(), 3 | 4 | 6 | 8) && tag.chars().all(|c| c.is_ascii_hexdigit()) {
        let has_digit = tag.chars().any(|c| c.is_ascii_digit());
        let mut chars = tag.chars();
        let first = chars.next();
        let all_same = first.is_some_and(|first| chars.all(|c| c.eq_ignore_ascii_case(&first)));
        if has_digit || all_same {
            return true;
        }
    }
    false
}

/// Same tag rules as the Windows graph's `extract_inline_tags`: ignore
/// frontmatter/fenced and inline code, headings and CSS/hex noise; take at
/// most five unique tags per note.
fn extract_inline_tags(content: &str) -> Vec<String> {
    let lines: Vec<&str> = content.lines().collect();
    let frontmatter_lines = if lines.first().is_some_and(|line| line.trim() == "---") {
        lines
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, line)| matches!(line.trim(), "---" | "..."))
            .map(|(index, _)| index + 1)
            .unwrap_or(usize::MAX)
    } else {
        0
    };
    let mut tags = Vec::new();
    let mut in_fence = false;
    for (line_idx, raw_line) in content.lines().enumerate() {
        if line_idx < frontmatter_lines {
            continue;
        }
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || trimmed.is_empty() {
            continue;
        }
        let mut outside_code = String::with_capacity(raw_line.len());
        let mut in_inline_code = false;
        for ch in raw_line.chars() {
            if ch == '`' {
                in_inline_code = !in_inline_code;
                outside_code.push(' ');
            } else if !in_inline_code {
                outside_code.push(ch);
            }
        }
        for word in outside_code.split_whitespace() {
            let Some(rest) = word.strip_prefix('#') else {
                continue;
            };
            if rest.is_empty() || rest.starts_with('#') {
                continue;
            }
            let clean = rest.trim_matches(|c: char| {
                !c.is_alphanumeric() && c != '_' && c != '-' && c != '/'
            });
            if clean.is_empty() || looks_like_noise_tag(clean) {
                continue;
            }
            if !tags.iter().any(|tag| tag == clean) {
                tags.push(clean.to_owned());
                if tags.len() >= 5 {
                    return tags;
                }
            }
        }
    }
    tags
}

impl Runtime {
    /// Build the graph from `Runtime.files` (the same workspace snapshot the file
    /// tree uses). `force` is used by the in-page Refresh button and after a
    /// rename; opening the page otherwise reuses the snapshot for the same root.
    pub fn refresh_workspace_graph(&mut self, force: bool) {
        let Some(root) = self.workspace.clone() else {
            return;
        };
        if !force
            && self.workspace_graph.loaded
            && self.workspace_graph.workspace_root.as_deref() == Some(root.as_path())
        {
            return;
        }

        let library_name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "工作区".to_owned());
        let mut nodes = Vec::new();
        let mut contents = Vec::new();
        let mut seen_paths = HashSet::new();
        let mut tag_counts: HashMap<String, usize> = HashMap::new();
        for path in self.files.iter() {
            if nodes.len() >= MAX_NODES || !seen_paths.insert(path.clone()) {
                break;
            }
            let ext = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
            if !matches!(ext.to_ascii_lowercase().as_str(), "md" | "mc" | "markdown") {
                continue;
            }
            let title = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "文档".to_owned());
            let timestamp = std::fs::metadata(path)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs())
                .unwrap_or(0);
            let content = read_head(path).unwrap_or_default();
            let tags = extract_inline_tags(&content);
            for tag in &tags {
                *tag_counts.entry(tag.clone()).or_insert(0) += 1;
            }
            nodes.push(Node {
                path: path.clone(),
                title,
                library_name: library_name.clone(),
                color: LIB_COLOR,
                tags,
                link_count: 0,
                timestamp,
                x: 0.0,
                y: 0.0,
                vx: 0.0,
                vy: 0.0,
            });
            contents.push(content);
        }

        let mut by_title: HashMap<String, usize> = HashMap::new();
        for (idx, node) in nodes.iter().enumerate() {
            by_title.entry(node.title.to_lowercase()).or_insert(idx);
        }
        let mut edges = Vec::new();
        let mut seen_edges = HashSet::new();
        for (idx, content) in contents.iter().enumerate() {
            for link in crate::ui::text::scan_links(content) {
                let Some(target_key) = normalize_link_stem(&link.target) else {
                    continue;
                };
                let Some(&to_idx) = by_title.get(&target_key) else {
                    continue;
                };
                if to_idx == idx {
                    continue;
                }
                let pair = if idx < to_idx { (idx, to_idx) } else { (to_idx, idx) };
                if seen_edges.insert(pair) {
                    edges.push(Edge { from: pair.0, to: pair.1 });
                    nodes[idx].link_count += 1;
                    nodes[to_idx].link_count += 1;
                }
            }
        }

        let state = &mut self.workspace_graph;
        state.workspace_root = Some(root);
        state.loaded = true;
        state.nodes = nodes;
        state.edges = edges;
        state.libraries = if state.nodes.is_empty() {
            Vec::new()
        } else {
            vec![(library_name, LIB_COLOR)]
        };
        let mut ranked_tags: Vec<(String, usize)> = tag_counts.into_iter().collect();
        ranked_tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        state.tags = ranked_tags.into_iter().map(|(tag, _)| tag).collect();
        state.reset();
        state.relax_force_layout();
    }

    fn graph_canvas_center(&self) -> (f32, f32) {
        let canvas = self.workspace_graph.canvas_rect;
        (
            canvas.left + canvas.width() * 0.5,
            canvas.top + canvas.height() * 0.5,
        )
    }

    pub fn graph_set_timeline(&mut self, x: f32) -> bool {
        let track = self.workspace_graph.timeline_rect;
        if track.width() <= 0.0 {
            return false;
        }
        let next = ((x - track.left) / track.width()).clamp(0.0, 1.0);
        if (next - self.workspace_graph.timeline_ratio).abs() > 0.0005 {
            self.workspace_graph.timeline_ratio = next;
            true
        } else {
            false
        }
    }

    fn graph_finish_marquee(&mut self) -> bool {
        let Some((x0, y0, x1, y1)) = self.workspace_graph.marquee.take() else {
            return false;
        };
        let min_x = x0.min(x1);
        let max_x = x0.max(x1);
        let min_y = y0.min(y1);
        let max_y = y0.max(y1);
        let canvas = self.workspace_graph.canvas_rect;
        let cx = canvas.left + canvas.width() * 0.5 + self.workspace_graph.pan_x;
        let cy = canvas.top + canvas.height() * 0.5 + self.workspace_graph.pan_y;
        let zoom = if self.workspace_graph.zoom <= 0.05 {
            1.0
        } else {
            self.workspace_graph.zoom
        };
        for (idx, node) in self.workspace_graph.nodes.iter().enumerate() {
            let sx = cx + node.x * zoom;
            let sy = cy + node.y * zoom;
            if sx >= min_x && sx <= max_x && sy >= min_y && sy <= max_y {
                self.workspace_graph.selected.insert(idx);
            }
        }
        self.workspace_graph.rebuild_caches();
        true
    }

    /// Handles a click on the graph page. Must be called after the page has been
    /// painted once so `hits`, `canvas_rect` and `timeline_rect` are current.
    pub fn graph_click(&mut self, x: f32, y: f32) -> bool {
        self.workspace_graph.marquee = None;
        self.workspace_graph.pan_press = None;
        let Some(hit) = self.workspace_graph.hit_test(x, y) else {
            if self.workspace_graph.canvas_rect.contains(x, y) {
                if self.graph_shift_down || self.workspace_graph.box_select_mode {
                    self.workspace_graph.marquee = Some((x, y, x, y));
                } else {
                    self.workspace_graph.pan_press = Some((
                        x,
                        y,
                        self.workspace_graph.pan_x,
                        self.workspace_graph.pan_y,
                    ));
                }
                return true;
            }
            return false;
        };
        match hit {
            Hit::ToggleIsolated => {
                self.workspace_graph.only_isolated = !self.workspace_graph.only_isolated;
                self.workspace_graph.needs_auto_fit = true;
            }
            Hit::ToggleBoxSelect => {
                self.workspace_graph.box_select_mode = !self.workspace_graph.box_select_mode;
                self.workspace_graph.marquee = None;
            }
            Hit::Refresh => self.refresh_workspace_graph(true),
            Hit::LibraryFilter(index) => {
                self.workspace_graph.library_filter = index;
                self.workspace_graph.needs_auto_fit = true;
            }
            Hit::TagFilter(index) => {
                self.workspace_graph.tag_filter = index;
                self.workspace_graph.needs_auto_fit = true;
            }
            Hit::TimelineBar => {
                self.graph_set_timeline(x);
            }
            Hit::ZoomOut | Hit::ZoomIn => {
                let (cx, cy) = self.graph_canvas_center();
                let factor = if matches!(hit, Hit::ZoomOut) { 1.0 / 1.22 } else { 1.22 };
                self.workspace_graph.zoom_at(cx, cy, factor);
            }
            Hit::ZoomReset => {
                self.workspace_graph.zoom = 1.0;
                self.workspace_graph.pan_x = 0.0;
                self.workspace_graph.pan_y = 0.0;
                self.workspace_graph.needs_auto_fit = false;
            }
            Hit::ZoomFit => {
                let canvas = self.workspace_graph.canvas_rect;
                self.workspace_graph.fit_to_viewport(canvas);
                self.workspace_graph.needs_auto_fit = false;
            }
            Hit::Node(index) => {
                if self.graph_shift_down {
                    if !self.workspace_graph.selected.remove(&index) {
                        self.workspace_graph.selected.insert(index);
                    }
                    self.workspace_graph.rebuild_caches();
                    return true;
                }
                let path = self
                    .workspace_graph
                    .nodes
                    .get(index)
                    .map(|node| node.path.clone());
                if let Some(path) = path {
                    self.open_path(&path);
                    return true;
                }
            }
            Hit::ClearSelection => {
                self.workspace_graph.selected.clear();
            }
            Hit::SendToAi | Hit::CreateCanvas => {
                // Those products do not exist on macOS yet (#27/#25); the graph
                // renderer only exposes them after a selection exists.
            }
        }
        true
    }

    pub fn graph_drag(&mut self, x: f32, y: f32) -> bool {
        if let Some((sx, sy, spx, spy)) = self.workspace_graph.pan_press {
            self.workspace_graph.pan_x = spx + (x - sx);
            self.workspace_graph.pan_y = spy + (y - sy);
            self.workspace_graph.needs_auto_fit = false;
            return true;
        }
        if let Some((x0, y0, _, _)) = self.workspace_graph.marquee {
            let canvas = self.workspace_graph.canvas_rect;
            let cx = x.clamp(canvas.left, canvas.right);
            let cy = y.clamp(canvas.top, canvas.bottom);
            self.workspace_graph.marquee = Some((x0, y0, cx, cy));
            return true;
        }
        false
    }

    pub fn graph_pointer_up(&mut self) -> bool {
        let boxing = self.workspace_graph.marquee.is_some();
        self.workspace_graph.pan_press = None;
        if boxing {
            self.graph_finish_marquee()
        } else {
            false
        }
    }

    pub fn graph_wheel(&mut self, x: f32, y: f32, delta_y: f32) -> bool {
        if self.workspace_graph.toolbar_filter_rect.contains(x, y) {
            let max = self.workspace_graph.filter_max_scroll;
            let next = (self.workspace_graph.filter_scroll - delta_y)
                .clamp(0.0, max);
            if (next - self.workspace_graph.filter_scroll).abs() > 0.1 {
                self.workspace_graph.filter_scroll = next;
                return true;
            }
            return false;
        }
        let canvas = self.workspace_graph.canvas_rect;
        if canvas.contains(x, y) && delta_y.abs() > 0.001 {
            return self.workspace_graph.zoom_at(x, y, 1.15_f32.powf(delta_y / 90.0));
        }
        false
    }

    pub fn graph_hover(&mut self, x: f32, y: f32) -> bool {
        let next = self.workspace_graph.hit_test(x, y);
        if next != self.workspace_graph.hover_hit {
            self.workspace_graph.hover_hit = next;
            return true;
        }
        false
    }

    pub fn graph_page_active(&self) -> bool {
        self.main_view == crate::platform_macos::tabs::MainView::Page(PageKind::Graph)
    }
}

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use mochi_core::canvas::{CanvasDocument, Card, Target};
use mochi_core::domain::Library;
use mochi_core::markdown_lite::{
    code_fence_prefix, frontmatter_boundary, FrontmatterBoundary, FrontmatterPolicy,
};
use mochi_core::paths;

use crate::app::state::{shift_down, Drag, DragTarget};
use crate::app::App;
use crate::ui::chrome::WorkspaceView;
use crate::ui::workspace_graph::{Edge, Hit, Node};

/// 工作区图谱的低饱和度配色。
const LIB_COLORS: &[u32] = &[
    0x4A6FA5, // 青黛 Indigo Slate
    0x4E8774, // 竹青 Celadon Jade
    0xB57C4A, // 赭石 Warm Ochre
    0x7B6894, // 暮紫 Dusk Plum
    0xB55B5B, // 绾砂 Muted Cinnabar
    0x467E8C, // 苍青 Teal Mist
    0x6C8258, // 松烟 Pine Olive
    0x8E6C5E, // 檀褐 Sandalwood
];

const MAX_FILES_PER_LIBRARY: usize = 240;
const MAX_READ_BYTES: u64 = 32 * 1024;

impl App {
    pub(super) fn open_workspace_graph(&mut self, isolated_only: bool) {
        self.state.view = WorkspaceView::Graph;
        self.workspace_graph.only_isolated = isolated_only;
        self.workspace_graph.marquee = None;
        self.workspace_graph.pan_press = None;
        self.refresh_workspace_graph(false);
        self.workspace_graph.needs_auto_fit = true;
        self.invalidate_main();
        self.sync_state();
    }

    pub(super) fn refresh_workspace_graph(&mut self, force: bool) {
        let Some(ws) = self.shell.workspace() else {
            return;
        };
        if !force
            && self.workspace_graph.loaded
            && self.workspace_graph.workspace_root.as_ref() == Some(&ws.root)
        {
            return;
        }

        let mut nodes = Vec::new();
        let mut stem_to_idx: HashMap<String, usize> = HashMap::new();
        let mut libraries_out = Vec::new();
        let mut tag_counts: HashMap<String, usize> = HashMap::new();

        for lib in &ws.libraries {
            if is_excluded_library(lib, &ws.root) {
                continue;
            }
            let mut files = Vec::new();
            collect_graph_files(Path::new(&lib.path), 0, &mut files);
            if files.is_empty() {
                continue;
            }
            let color = LIB_COLORS[libraries_out.len() % LIB_COLORS.len()];
            libraries_out.push((lib.name.clone(), color));

            for file in files.into_iter().take(MAX_FILES_PER_LIBRARY) {
                let title = file
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "文档".to_owned());
                let timestamp = std::fs::metadata(&file)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let idx = nodes.len();
                stem_to_idx.entry(title.to_lowercase()).or_insert(idx);
                nodes.push(Node {
                    path: file,
                    title,
                    library_name: lib.name.clone(),
                    color,
                    tags: Vec::new(),
                    link_count: 0,
                    timestamp,
                    x: 0.0,
                    y: 0.0,
                    vx: 0.0,
                    vy: 0.0,
                });
            }
        }

        let mut edges = Vec::new();
        let mut seen_edges: HashSet<(usize, usize)> = HashSet::new();

        for idx in 0..nodes.len() {
            let Some(content) = read_head_utf8(&nodes[idx].path, MAX_READ_BYTES) else {
                continue;
            };
            let tags = extract_inline_tags(&content);
            for t in &tags {
                *tag_counts.entry(t.clone()).or_insert(0) += 1;
            }
            nodes[idx].tags = tags;

            for link in crate::ui::text::scan_links(&content) {
                let Some(target_key) = normalize_link_stem(&link.target) else {
                    continue;
                };
                if let Some(&to_idx) = stem_to_idx.get(&target_key) {
                    if to_idx != idx {
                        let pair = if idx < to_idx {
                            (idx, to_idx)
                        } else {
                            (to_idx, idx)
                        };
                        if seen_edges.insert(pair) {
                            edges.push(Edge {
                                from: idx,
                                to: to_idx,
                            });
                            nodes[idx].link_count += 1;
                            nodes[to_idx].link_count += 1;
                        }
                    }
                }
            }
        }

        let mut ranked_tags: Vec<(String, usize)> = tag_counts.into_iter().collect();
        ranked_tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let tags_vec: Vec<String> = ranked_tags.into_iter().map(|(t, _)| t).collect();

        self.workspace_graph.workspace_root = Some(ws.root.clone());
        self.workspace_graph.loaded = true;
        self.workspace_graph.nodes = nodes;
        self.workspace_graph.edges = edges;
        self.workspace_graph.libraries = libraries_out;
        self.workspace_graph.tags = tags_vec;
        self.workspace_graph.library_filter = None;
        self.workspace_graph.tag_filter = None;
        self.workspace_graph.reset();
        self.workspace_graph.relax_force_layout();
    }

    pub(super) fn on_workspace_graph_click(&mut self, x: f32, y: f32) {
        self.workspace_graph.marquee = None;
        self.workspace_graph.pan_press = None;

        let Some(hit) = self.workspace_graph.hit_test(x, y) else {
            if self.workspace_graph.canvas_rect.contains(x, y) {
                if shift_down() || self.workspace_graph.box_select_mode {
                    self.workspace_graph.marquee = Some((x, y, x, y));
                    self.drag = Some(Drag {
                        target: DragTarget::WorkspaceGraphMarquee,
                        grab_offset: 0.0,
                    });
                } else {
                    self.workspace_graph.pan_press =
                        Some((x, y, self.workspace_graph.pan_x, self.workspace_graph.pan_y));
                    self.drag = Some(Drag {
                        target: DragTarget::WorkspaceGraphPan,
                        grab_offset: 0.0,
                    });
                }
                self.invalidate_main();
            }
            return;
        };

        match hit {
            Hit::ToggleIsolated => {
                self.workspace_graph.only_isolated = !self.workspace_graph.only_isolated;
                self.workspace_graph.needs_auto_fit = true;
                self.invalidate_main();
            }
            Hit::ToggleBoxSelect => {
                self.workspace_graph.box_select_mode = !self.workspace_graph.box_select_mode;
                self.invalidate_main();
            }
            Hit::Refresh => {
                self.refresh_workspace_graph(true);
                self.invalidate_main();
            }
            Hit::LibraryFilter(lib) => {
                self.workspace_graph.library_filter = lib;
                self.workspace_graph.needs_auto_fit = true;
                self.invalidate_main();
            }
            Hit::TagFilter(tag) => {
                self.workspace_graph.tag_filter = tag;
                self.workspace_graph.needs_auto_fit = true;
                self.invalidate_main();
            }
            Hit::TimelineBar => {
                self.update_workspace_graph_timeline(x);
                self.drag = Some(Drag {
                    target: DragTarget::WorkspaceGraphTimeline,
                    grab_offset: 0.0,
                });
            }
            Hit::ZoomOut => {
                let c = self.workspace_graph.canvas_rect;
                let (cx, cy) = (c.left + c.width() * 0.5, c.top + c.height() * 0.5);
                if self.workspace_graph.zoom_at(cx, cy, 1.0 / 1.22) {
                    self.invalidate_main();
                }
            }
            Hit::ZoomIn => {
                let c = self.workspace_graph.canvas_rect;
                let (cx, cy) = (c.left + c.width() * 0.5, c.top + c.height() * 0.5);
                if self.workspace_graph.zoom_at(cx, cy, 1.22) {
                    self.invalidate_main();
                }
            }
            Hit::ZoomReset => {
                self.workspace_graph.zoom = 1.0;
                self.workspace_graph.pan_x = 0.0;
                self.workspace_graph.pan_y = 0.0;
                self.workspace_graph.needs_auto_fit = false;
                self.invalidate_main();
            }
            Hit::ZoomFit => {
                let canvas = self.workspace_graph.canvas_rect;
                self.workspace_graph.fit_to_viewport(canvas);
                self.workspace_graph.needs_auto_fit = false;
                self.invalidate_main();
            }
            Hit::Node(idx) => {
                if shift_down() {
                    if !self.workspace_graph.selected.remove(&idx) {
                        self.workspace_graph.selected.insert(idx);
                    }
                    self.invalidate_main();
                } else if let Some(node) = self.workspace_graph.nodes.get(idx).cloned() {
                    self.open_link_file_from_ui(&node.path);
                    self.state.view = WorkspaceView::Editor;
                    self.invalidate_main();
                    self.sync_state();
                }
            }
            Hit::SendToAi => self.send_selected_graph_nodes_to_ai(),
            Hit::CreateCanvas => self.create_canvas_from_selected_graph_nodes(),
            Hit::ClearSelection => {
                self.workspace_graph.selected.clear();
                self.invalidate_main();
            }
        }
    }

    pub(super) fn update_workspace_graph_hover(&mut self, x: f32, y: f32) -> bool {
        if self.state.view != WorkspaceView::Graph {
            if self.workspace_graph.hover_hit.take().is_some() {
                return true;
            }
            return false;
        }
        let next = self.workspace_graph.hit_test(x, y);
        if next != self.workspace_graph.hover_hit {
            self.workspace_graph.hover_hit = next;
            self.invalidate_main();
            return true;
        }
        false
    }

    pub(super) fn update_workspace_graph_pan(&mut self, x: f32, y: f32) -> bool {
        let Some((sx, sy, spx, spy)) = self.workspace_graph.pan_press else {
            return false;
        };
        self.workspace_graph.pan_x = spx + (x - sx);
        self.workspace_graph.pan_y = spy + (y - sy);
        self.workspace_graph.needs_auto_fit = false;
        self.invalidate_main();
        true
    }

    pub(super) fn finish_workspace_graph_pan(&mut self, x: f32, y: f32) {
        if let Some((sx, sy, _, _)) = self.workspace_graph.pan_press.take() {
            let moved = (x - sx).hypot(y - sy);
            if moved < 5.0 && !self.workspace_graph.selected.is_empty() {
                self.workspace_graph.selected.clear();
                self.invalidate_main();
            }
        }
    }

    pub(super) fn update_workspace_graph_timeline(&mut self, x: f32) -> bool {
        let tr = self.workspace_graph.timeline_rect;
        if tr.width() <= 0.0 {
            return false;
        }
        let next = ((x - tr.left) / tr.width()).clamp(0.0, 1.0);
        if (next - self.workspace_graph.timeline_ratio).abs() > 0.0005 {
            self.workspace_graph.timeline_ratio = next;
            self.invalidate_main();
            return true;
        }
        false
    }

    pub(super) fn update_workspace_graph_marquee(&mut self, x: f32, y: f32) -> bool {
        if let Some((x0, y0, _, _)) = self.workspace_graph.marquee {
            let canvas = self.workspace_graph.canvas_rect;
            let cx = if canvas.is_empty() {
                x
            } else {
                x.clamp(canvas.left, canvas.right)
            };
            let cy = if canvas.is_empty() {
                y
            } else {
                y.clamp(canvas.top, canvas.bottom)
            };
            self.workspace_graph.marquee = Some((x0, y0, cx, cy));
            self.invalidate_main();
            return true;
        }
        false
    }

    pub(super) fn finish_workspace_graph_marquee(&mut self) {
        let Some((x0, y0, x1, y1)) = self.workspace_graph.marquee.take() else {
            return;
        };
        let min_x = x0.min(x1);
        let max_x = x0.max(x1);
        let min_y = y0.min(y1);
        let max_y = y0.max(y1);
        if (max_x - min_x) < 6.0 && (max_y - min_y) < 6.0 {
            self.workspace_graph.selected.clear();
            self.invalidate_main();
            return;
        }
        let canvas = self.workspace_graph.canvas_rect;
        let cx = canvas.left + canvas.width() * 0.5 + self.workspace_graph.pan_x;
        let cy = canvas.top + canvas.height() * 0.5 + self.workspace_graph.pan_y;
        let zoom = if self.workspace_graph.zoom <= 0.05 {
            1.0
        } else {
            self.workspace_graph.zoom
        };
        let visible = self.workspace_graph.visible_mask();
        if !shift_down() {
            self.workspace_graph.selected.clear();
        }
        for (idx, node) in self.workspace_graph.nodes.iter().enumerate() {
            if !visible.get(idx).copied().unwrap_or(false) {
                continue;
            }
            let sx = cx + node.x * zoom;
            let sy = cy + node.y * zoom;
            if sx >= min_x && sx <= max_x && sy >= min_y && sy <= max_y {
                self.workspace_graph.selected.insert(idx);
            }
        }
        self.invalidate_main();
    }

    pub(super) fn on_workspace_graph_wheel(&mut self, x: f32, y: f32, notches: f32, step: f32) {
        if self.workspace_graph.toolbar_filter_rect.contains(x, y) {
            let max = self.workspace_graph.filter_max_scroll;
            let next = (self.workspace_graph.filter_scroll - step).clamp(0.0, max);
            if (next - self.workspace_graph.filter_scroll).abs() > 0.1 {
                self.workspace_graph.filter_scroll = next;
                self.invalidate_main();
            }
            return;
        }
        if self.workspace_graph.canvas_rect.contains(x, y) && notches.abs() > 0.001 {
            let factor = 1.15_f32.powf(notches);
            if self.workspace_graph.zoom_at(x, y, factor) {
                self.invalidate_main();
            }
        }
    }

    fn send_selected_graph_nodes_to_ai(&mut self) {
        let paths: Vec<PathBuf> = self
            .workspace_graph
            .selected
            .iter()
            .filter_map(|i| self.workspace_graph.nodes.get(*i).map(|n| n.path.clone()))
            .collect();
        if paths.is_empty() {
            return;
        }
        let count = paths.len();
        self.add_ai_attachments(paths);
        self.ai.panel.input.set_text(&format!(
            "请对选中的这 {count} 篇笔记进行主题综述、核心观点提炼与关联分析："
        ));
        self.state.ai_panel_open = true;
        self.state.right_panel = crate::ui::chrome::RightPanel::Assistant;
        self.focus = crate::app::state::Focus::AiInput;
        self.invalidate_main();
        self.sync_state();
    }

    fn create_canvas_from_selected_graph_nodes(&mut self) {
        let selected_nodes: Vec<Node> = self
            .workspace_graph
            .selected
            .iter()
            .filter_map(|i| self.workspace_graph.nodes.get(*i).cloned())
            .collect();
        if selected_nodes.is_empty() {
            return;
        }
        let Some(parent) = self.shell.tree_root() else {
            return;
        };
        let name = format!(
            "图谱精选-{}.mcanvas",
            chrono::Local::now().format("%m%d-%H%M")
        );
        let Ok(canvas_path) = self.shell.create_canvas(&parent, &name) else {
            return;
        };

        let workspace_root = self.shell.workspace().map(|ws| ws.root.clone());
        let mut doc = CanvasDocument::empty();
        for (i, node) in selected_nodes.iter().enumerate() {
            let col = (i % 3) as f64;
            let row = (i / 3) as f64;
            let url = mochi_core::mochi_url::build_mochi_resource_url(
                &node.path,
                mochi_core::mochi_url::ResourceKind::File,
                workspace_root.as_deref(),
            );
            doc.cards.push(Card {
                color: None,
                id: format!("graph-card-{}", i + 1),
                x: 80.0 + col * 280.0,
                y: 80.0 + row * 190.0,
                width: 240.0,
                height: 150.0,
                target: Target::Mochi { url },
            });
        }
        if let Ok(json) = mochi_core::canvas::serialize(&doc) {
            let _ = std::fs::write(&canvas_path, json);
        }
        let _ = self.open_file_from_ui(&canvas_path);
        self.state.view = WorkspaceView::Editor;
        self.invalidate_main();
        self.sync_state();
    }
}

fn is_excluded_system_name(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.starts_with('.') || trimmed.starts_with('_') {
        return true;
    }
    let lower = trimmed.to_lowercase();
    matches!(
        lower.as_str(),
        "agents"
            | "skills"
            | "tools"
            | "mcps"
            | "mcp"
            | "quickactions"
            | "quick_actions"
            | "quick-actions"
            | "agent配置"
            | "ai提示词"
            | "ai prompts"
            | "prompts"
            | "export"
            | "exports"
            | "导出"
            | "schedule"
            | "日程待办"
            | "assets"
            | "attachments"
            | "images"
            | "img"
            | "media"
            | "node_modules"
            | "target"
            | "dist"
            | "build"
            | "trash"
            | "回收站"
    )
}

fn is_excluded_library(lib: &Library, ws_root: &Path) -> bool {
    if !lib.kind.is_empty() && lib.kind != "knowledge-base" {
        return true;
    }
    if is_excluded_system_name(&lib.name) {
        return true;
    }
    let lib_path = Path::new(&lib.path);
    if let Some(dir_name) = lib_path.file_name().and_then(|n| n.to_str()) {
        if is_excluded_system_name(dir_name) {
            return true;
        }
    }
    let blocked_roots = [
        paths::mochi_dir(ws_root),
        ws_root.join(paths::AGENT_CONFIG_DIR),
        ws_root.join(paths::LEGACY_AGENT_CONFIG_DIR),
        ws_root.join(paths::SCHEDULE_DIR_NAME),
        ws_root.join("Export"),
        ws_root.join("Exports"),
    ];
    blocked_roots
        .iter()
        .any(|root| paths::path_is_within(root, lib_path))
}

fn is_excluded_graph_file(path: &Path) -> bool {
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return true;
    };
    let lower_name = file_name.to_ascii_lowercase();
    if matches!(
        lower_name.as_str(),
        "skill.md"
            | "tool.md"
            | "mcp.md"
            | "agent.md"
            | "agents.md"
            | "claude.md"
            | "prompt.md"
            | "system.md"
            | "quickaction.md"
    ) {
        return true;
    }
    // 兼容已保存在用户工作区的旧版官方手册。
    if [
        "Inkcove-使用手册.mc",
        "Inkcove-Quick-Start.md",
        "Inkcove-Shortcuts.md",
        "Inkcove-AI-Guide.md",
        "Inkcove-新手使用说明.mc",
        "Inkcove-全部说明.md",
        "Inkcove-快捷键.md",
        "Inkcove-AI 的一百个事实.mc",
        "Inkcove-常用场景.mc",
        "墨池-新手使用说明.mc",
        "墨池-全部说明.md",
        "墨池-快捷键.md",
        "墨池AI的一百个事实.mc",
        "墨池-常用场景.mc",
    ]
    .iter()
    .any(|name| name.eq_ignore_ascii_case(file_name))
    {
        return true;
    }
    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
        // 排除自动导入残留的随机哈希附件桩文件（如 import-bhs507...）
        if let Some(rest) = stem.strip_prefix("import-") {
            if rest.len() >= 7
                && rest
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                return true;
            }
        }
    }
    false
}

fn collect_graph_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 || out.len() >= MAX_FILES_PER_LIBRARY {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES_PER_LIBRARY {
            break;
        }
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.')
            || name.ends_with(".assets")
            || name.ends_with(".files")
            || name.ends_with(".documents")
        {
            continue;
        }
        if p.is_dir() {
            if is_excluded_system_name(&name) {
                continue;
            }
            collect_graph_files(&p, depth + 1, out);
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("mc"))
            && !is_excluded_graph_file(&p)
        {
            out.push(p);
        }
    }
}

fn read_head_utf8(path: &Path, max_bytes: u64) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity(4096);
    file.take(max_bytes).read_to_end(&mut buf).ok()?;
    while !buf.is_empty() {
        if let Ok(s) = std::str::from_utf8(&buf) {
            return Some(s.to_owned());
        }
        buf.pop();
    }
    Some(String::new())
}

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

fn looks_like_noise_tag(tag: &str) -> bool {
    let char_count = tag.chars().count();
    if char_count == 0 || char_count > 24 {
        return true;
    }
    // 排除纯数字（如 #0、#1、#2026）
    if tag.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    // 单字符 ASCII（如 #a、#x）视为噪音，保留中文单字标签（如 #书）
    if char_count == 1 && tag.is_ascii() {
        return true;
    }
    // 排除 CSS 十六进制颜色值（如 #fff、#000000、#3b82f6）
    if matches!(tag.len(), 3 | 4 | 6 | 8) && tag.chars().all(|c| c.is_ascii_hexdigit()) {
        let has_digit = tag.chars().any(|c| c.is_ascii_digit());
        let all_same = {
            let mut chars = tag.chars();
            let first = chars.next();
            first.is_some_and(|f| chars.all(|c| c.eq_ignore_ascii_case(&f)))
        };
        if has_digit || all_same {
            return true;
        }
    }
    false
}

fn extract_inline_tags(content: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut in_fence = false;
    let frontmatter_lines = match frontmatter_boundary(
        content,
        FrontmatterPolicy {
            trim_opening: true,
            trim_closing: true,
            require_opening_newline: false,
            ..FrontmatterPolicy::markdown()
        },
    ) {
        FrontmatterBoundary::Closed { line_count, .. } => line_count,
        FrontmatterBoundary::Unclosed { .. } => usize::MAX,
        FrontmatterBoundary::Absent => 0,
    };

    for (line_idx, raw_line) in content.lines().enumerate() {
        if line_idx < frontmatter_lines {
            continue;
        }
        let trimmed = raw_line.trim();
        if code_fence_prefix(trimmed).is_some() {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || trimmed.is_empty() {
            continue;
        }

        // 跳过行内代码 `...`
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
            let clean = rest
                .trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-' && c != '/');
            if clean.is_empty() || looks_like_noise_tag(clean) {
                continue;
            }
            if !tags.iter().any(|t| t == clean) {
                tags.push(clean.to_owned());
                if tags.len() >= 5 {
                    return tags;
                }
            }
        }
    }
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_inline_tags_without_headings_code_or_hex_noise() {
        let md = "---\ntitle: demo\n# yaml comment\n---\n# 标题\n这是一篇关于 #Rust 和 #Direct2D 的 #网络安全 笔记\n颜色 `#3b82f6` 与 #0 #123 #fff 不应算标签\n```python\n#comment_in_code\nx = 1 #inline_comment\n```";
        let tags = extract_inline_tags(md);
        assert_eq!(tags, vec!["Rust", "Direct2D", "网络安全"]);
    }

    #[test]
    fn excludes_builtin_agent_mcp_skill_tool_libraries_and_files() {
        let ws = Path::new("D:/demo-ws");
        let builtin_ai = Library {
            name: "Agent配置".into(),
            kind: "ai-prompts".into(),
            path: "D:/demo-ws/Agent配置".into(),
            ..Default::default()
        };
        assert!(is_excluded_library(&builtin_ai, ws));

        for name in [
            "Skills",
            "Tools",
            "Agents",
            "MCPs",
            "QuickActions",
            "Export",
            "日程待办",
        ] {
            let legacy_lib = Library {
                name: name.into(),
                kind: "knowledge-base".into(),
                path: format!("D:/demo-ws/知识库/{name}"),
                ..Default::default()
            };
            assert!(
                is_excluded_library(&legacy_lib, ws),
                "expected {name} library to be excluded"
            );
        }

        let user_lib = Library {
            name: "计算机通识".into(),
            kind: "knowledge-base".into(),
            path: "D:/demo-ws/知识库/计算机通识".into(),
            ..Default::default()
        };
        assert!(!is_excluded_library(&user_lib, ws));

        assert!(is_excluded_graph_file(Path::new("D:/demo-ws/SKILL.md")));
        assert!(is_excluded_graph_file(Path::new("D:/demo-ws/TOOL.md")));
        assert!(is_excluded_graph_file(Path::new("D:/demo-ws/MCP.md")));
        assert!(is_excluded_graph_file(Path::new(
            "D:/demo-ws/知识库/Inkcove/Inkcove-新手使用说明.mc"
        )));
        assert!(is_excluded_graph_file(Path::new(
            "D:/demo-ws/知识库/墨池/墨池-新手使用说明.mc"
        )));
        assert!(is_excluded_graph_file(Path::new(
            "D:/demo-ws/知识库/Inkcove/Inkcove-使用手册.mc"
        )));
        assert!(is_excluded_graph_file(Path::new(
            "D:/demo-ws/Knowledge Base/Inkcove/INKCOVE-QUICK-START.MD"
        )));
        assert!(is_excluded_graph_file(Path::new(
            "D:/demo-ws/import-bhs507abc123.md"
        )));
        assert!(!is_excluded_graph_file(Path::new("D:/demo-ws/进程管理.md")));
    }

    #[test]
    fn graph_canvas_pans_boxes_zooms_and_drags_timeline_without_stuck_marquee() {
        let fixture = crate::test_support::SettingsFixture::new();
        let ws_dir_dir = tempfile::tempdir().unwrap();
        let ws_dir = ws_dir_dir.path().to_path_buf();
        let user_lib = ws_dir.join("知识库").join("计算机通识");
        let builtin_tools = ws_dir.join("知识库").join("Tools");
        std::fs::create_dir_all(&user_lib).unwrap();
        std::fs::create_dir_all(&builtin_tools).unwrap();
        std::fs::write(
            user_lib.join("操作系统.md"),
            "进程调度与虚拟内存 #OS [[计算机网络]]",
        )
        .unwrap();
        std::fs::write(user_lib.join("计算机网络.md"), "TCP 拥塞控制").unwrap();
        std::fs::write(builtin_tools.join("TOOL.md"), "built-in tool").unwrap();

        let mut app = App::with_settings(fixture.service()).unwrap();
        app.shell.open_workspace(&ws_dir, || {}).unwrap();
        app.editor_area = crate::ui::layout::Rect::new(200.0, 40.0, 1100.0, 720.0);
        app.open_workspace_graph(false);

        // 图谱应保留两篇样例笔记及一条关联边，过滤内置 Tools 库及其 `TOOL.md`。
        assert_eq!(app.workspace_graph.nodes.len(), 2);
        assert_eq!(app.workspace_graph.edges.len(), 1);
        assert_eq!(app.workspace_graph.libraries.len(), 1);
        assert_eq!(app.workspace_graph.libraries[0].0, "计算机通识");

        app.workspace_graph.needs_auto_fit = false;
        app.workspace_graph.zoom = 1.0;
        app.workspace_graph.pan_x = 0.0;
        app.workspace_graph.pan_y = 0.0;

        let mut list = crate::ui::draw::DrawList::new();
        let p = crate::ui::theme::tokens().palette(false);
        crate::ui::workspace_graph::paint(&mut list, app.editor_area, &mut app.workspace_graph, p);

        // 1. 普通按下空白画布进入平移拖拽，绝不残留蓝框 marquee
        let cx = app.workspace_graph.canvas_rect.left + 30.0;
        let cy = app.workspace_graph.canvas_rect.top + 30.0;
        app.on_workspace_graph_click(cx, cy);
        assert!(app.is_dragging());
        assert!(app.workspace_graph.marquee.is_none());
        app.on_mouse_move(cx + 45.0, cy + 30.0);
        assert!((app.workspace_graph.pan_x - 45.0).abs() < 0.01);
        assert!((app.workspace_graph.pan_y - 30.0).abs() < 0.01);
        app.end_drag_at(cx + 45.0, cy + 30.0);
        assert!(!app.is_dragging());
        app.on_mouse_move(cx + 120.0, cy + 120.0);
        assert!(app.workspace_graph.marquee.is_none());

        // 2. 开启框选模式后拖拽框选并在松开后立即清除蓝框
        app.workspace_graph.pan_x = 0.0;
        app.workspace_graph.pan_y = 0.0;
        app.workspace_graph.box_select_mode = true;
        let c = app.workspace_graph.canvas_rect;
        app.on_workspace_graph_click(c.left + 20.0, c.top + 20.0);
        assert!(app.is_dragging());
        assert!(app.workspace_graph.marquee.is_some());
        app.on_mouse_move(c.right - 20.0, c.bottom - 20.0);
        app.end_drag_at(c.right - 20.0, c.bottom - 20.0);
        assert!(app.workspace_graph.marquee.is_none());
        assert!(!app.workspace_graph.selected.is_empty());

        // 3. 底部时间轴支持按住连续拖动
        let tr = app.workspace_graph.timeline_rect;
        app.on_workspace_graph_click(tr.left + tr.width() * 0.8, tr.top);
        assert_eq!(
            app.drag.map(|d| d.target),
            Some(DragTarget::WorkspaceGraphTimeline)
        );
        app.on_mouse_move(tr.left + tr.width() * 0.25, tr.top);
        assert!((app.workspace_graph.timeline_ratio - 0.25).abs() < 0.02);
        app.end_drag_at(tr.left + tr.width() * 0.25, tr.top);

        // 4. 滚轮以指针为中心缩放
        let z0 = app.workspace_graph.zoom;
        app.on_wheel(c.left + 200.0, c.top + 180.0, 120);
        assert!(app.workspace_graph.zoom > z0);
    }
}

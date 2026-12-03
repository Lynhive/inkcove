//! 工作区双链知识图谱的力导向状态、筛选栏、时间轴与画布绘制。
use crate::ui::interaction::{HitList, ScrollState};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use chrono::{TimeZone, Utc};

use crate::ui::draw::{Align, DrawList, TextStyle};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::text;
use crate::ui::theme::{self, Palette};
use crate::ui::zoom::anchored_pan_f32;

pub const MIN_ZOOM: f32 = 0.20;
pub const MAX_ZOOM: f32 = 4.00;

#[derive(Debug, Clone)]
pub struct Node {
    pub path: PathBuf,
    pub title: String,
    pub library_name: String,
    pub color: u32,
    pub tags: Vec<String>,
    pub link_count: usize,
    pub timestamp: u64,
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hit {
    ToggleIsolated,
    ToggleBoxSelect,
    Refresh,
    LibraryFilter(Option<usize>),
    TagFilter(Option<usize>),
    TimelineBar,
    ZoomOut,
    ZoomReset,
    ZoomIn,
    ZoomFit,
    Node(usize),
    SendToAi,
    CreateCanvas,
    ClearSelection,
}

#[derive(Debug, Default)]
pub struct State {
    pub workspace_root: Option<PathBuf>,
    pub loaded: bool,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub libraries: Vec<(String, u32)>,
    pub tags: Vec<String>,
    pub only_isolated: bool,
    pub box_select_mode: bool,
    pub library_filter: Option<usize>,
    pub tag_filter: Option<usize>,
    pub filter_scroll: f32,
    pub filter_max_scroll: f32,
    pub toolbar_filter_rect: Rect,
    pub timeline_ratio: f32,
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom: f32,
    pub needs_auto_fit: bool,
    pub pan_press: Option<(f32, f32, f32, f32)>,
    pub hover_hit: Option<Hit>,
    pub selected: HashSet<usize>,
    pub marquee: Option<(f32, f32, f32, f32)>,
    pub canvas_rect: Rect,
    pub timeline_rect: Rect,
    pub hits: Vec<(Rect, Hit)>,
    sorted_timestamps: Vec<u64>,
    neighbors: Vec<Vec<usize>>,
    node_order_by_degree: Vec<usize>,
}

impl State {
    pub fn reset(&mut self) {
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.zoom = 1.0;
        self.timeline_ratio = 1.0;
        self.filter_scroll = 0.0;
        self.selected.clear();
        self.marquee = None;
        self.pan_press = None;
        self.hover_hit = None;
        self.needs_auto_fit = true;
    }

    pub fn rebuild_caches(&mut self) {
        let n = self.nodes.len();
        let mut ts: Vec<u64> = self
            .nodes
            .iter()
            .map(|node| node.timestamp)
            .filter(|&t| t > 0)
            .collect();
        ts.sort_unstable();
        self.sorted_timestamps = ts;

        let mut neighbors = vec![Vec::new(); n];
        for edge in &self.edges {
            if edge.from < n && edge.to < n && edge.from != edge.to {
                if !neighbors[edge.from].contains(&edge.to) {
                    neighbors[edge.from].push(edge.to);
                }
                if !neighbors[edge.to].contains(&edge.from) {
                    neighbors[edge.to].push(edge.from);
                }
            }
        }
        self.neighbors = neighbors;

        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| {
            self.nodes[b]
                .link_count
                .cmp(&self.nodes[a].link_count)
                .then_with(|| a.cmp(&b))
        });
        self.node_order_by_degree = order;
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.hits)
            .last_at(x, y)
            .map(|(_, h)| h.clone())
    }

    pub fn cutoff_timestamp(&self) -> Option<u64> {
        if self.sorted_timestamps.is_empty() || self.timeline_ratio >= 0.999 {
            None
        } else {
            let last = self.sorted_timestamps.len() - 1;
            let idx = (last as f32 * self.timeline_ratio.clamp(0.0, 1.0)).round() as usize;
            Some(self.sorted_timestamps[idx.min(last)])
        }
    }

    pub fn visible_mask(&self) -> Vec<bool> {
        let cutoff = self.cutoff_timestamp().unwrap_or(u64::MAX);
        let lib_name = self
            .library_filter
            .and_then(|i| self.libraries.get(i))
            .map(|(n, _)| n.as_str());
        let tag_name = self
            .tag_filter
            .and_then(|i| self.tags.get(i))
            .map(String::as_str);

        self.nodes
            .iter()
            .map(|n| {
                if n.timestamp > 0 && n.timestamp > cutoff {
                    return false;
                }
                if self.only_isolated && n.link_count > 0 {
                    return false;
                }
                if let Some(lib) = lib_name {
                    if n.library_name != lib {
                        return false;
                    }
                }
                if let Some(tag) = tag_name {
                    if !n.tags.iter().any(|t| t == tag) {
                        return false;
                    }
                }
                true
            })
            .collect()
    }

    pub fn zoom_at(&mut self, anchor_x: f32, anchor_y: f32, factor: f32) -> bool {
        let old_zoom = if self.zoom <= 0.05 { 1.0 } else { self.zoom };
        let next_zoom = (old_zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (next_zoom - old_zoom).abs() < 0.0005 {
            return false;
        }
        let canvas = self.canvas_rect;
        if !canvas.is_empty() {
            let base_cx = canvas.left + canvas.width() * 0.5;
            let base_cy = canvas.top + canvas.height() * 0.5;
            self.pan_x =
                anchored_pan_f32(base_cx + self.pan_x, old_zoom, next_zoom, anchor_x) - base_cx;
            self.pan_y =
                anchored_pan_f32(base_cy + self.pan_y, old_zoom, next_zoom, anchor_y) - base_cy;
        }
        self.zoom = next_zoom;
        self.needs_auto_fit = false;
        true
    }

    pub fn fit_to_viewport(&mut self, canvas: Rect) {
        if canvas.width() < 80.0 || canvas.height() < 80.0 || self.nodes.is_empty() {
            self.pan_x = 0.0;
            self.pan_y = 0.0;
            self.zoom = 1.0;
            return;
        }
        let visible = self.visible_mask();
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut count = 0usize;
        for (idx, node) in self.nodes.iter().enumerate() {
            if !visible.get(idx).copied().unwrap_or(true) {
                continue;
            }
            min_x = min_x.min(node.x);
            max_x = max_x.max(node.x);
            min_y = min_y.min(node.y);
            max_y = max_y.max(node.y);
            count += 1;
        }
        if count == 0 {
            self.pan_x = 0.0;
            self.pan_y = 0.0;
            self.zoom = 1.0;
            return;
        }
        let span_x = (max_x - min_x).max(120.0) + 96.0;
        let span_y = (max_y - min_y).max(120.0) + 96.0;
        let avail_w = (canvas.width() - 64.0).max(120.0);
        let avail_h = (canvas.height() - 64.0).max(120.0);
        let fit_zoom = (avail_w / span_x).min(avail_h / span_y).clamp(0.32, 1.35);
        let mid_x = (min_x + max_x) * 0.5;
        let mid_y = (min_y + max_y) * 0.5;
        self.zoom = fit_zoom;
        self.pan_x = -mid_x * fit_zoom;
        self.pan_y = -mid_y * fit_zoom;
    }

    /// 按知识库和连接度初始化节点位置，再用空间网格计算近邻斥力，结合连边弹力和向心力调整布局。
    pub fn relax_force_layout(&mut self) {
        self.rebuild_caches();
        let n = self.nodes.len();
        if n == 0 {
            return;
        }
        if self.zoom <= 0.05 {
            self.zoom = 1.0;
        }

        let lib_count = self.libraries.len().max(1) as f32;
        let lib_index_map: HashMap<&str, usize> = self
            .libraries
            .iter()
            .enumerate()
            .map(|(idx, (name, _))| (name.as_str(), idx))
            .collect();

        // 1. 依据所属知识库扇区 + 节点关联度进行初始星团分布：高连接中心节点靠内，孤立节点分布在外环
        let spread = 26.0 * (n as f32).sqrt().max(4.0);
        for (i, node) in self.nodes.iter_mut().enumerate() {
            let lib_idx = lib_index_map
                .get(node.library_name.as_str())
                .copied()
                .unwrap_or(0) as f32;
            let sector = (lib_idx / lib_count) * std::f32::consts::TAU;
            let golden = (i as f32) * 2.399_963_1;
            let angle = sector * 0.65 + golden * 0.35 + (golden.sin() * 0.45);
            let degree_pull = 1.0 / (1.0 + (node.link_count as f32) * 0.35);
            let rank_ratio = ((i + 1) as f32 / n as f32).sqrt();
            let radius = if node.link_count == 0 {
                spread * (0.58 + 0.42 * rank_ratio)
            } else {
                spread * (0.14 + 0.52 * rank_ratio * degree_pull)
            };
            node.x = angle.cos() * radius;
            node.y = angle.sin() * radius * 0.86;
            node.vx = 0.0;
            node.vy = 0.0;
        }

        // 2. 空间哈希网格近邻斥力 + 弹簧引力 + 柔和向心引力（20 轮快速收敛）
        let cell_size = 128.0_f32;
        let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::with_capacity(n);

        for step in 0..20 {
            let cooling = 1.0 - (step as f32 / 24.0);
            grid.clear();
            for (idx, node) in self.nodes.iter().enumerate() {
                let gx = (node.x / cell_size).floor() as i32;
                let gy = (node.y / cell_size).floor() as i32;
                grid.entry((gx, gy)).or_default().push(idx);
            }

            for i in 0..n {
                let (xi, yi) = (self.nodes[i].x, self.nodes[i].y);
                let gravity = if self.nodes[i].link_count > 0 {
                    0.032
                } else {
                    0.018
                };
                let mut fx = -xi * gravity;
                let mut fy = -yi * gravity;

                let gx = (xi / cell_size).floor() as i32;
                let gy = (yi / cell_size).floor() as i32;
                for dx_cell in -1..=1 {
                    for dy_cell in -1..=1 {
                        let Some(bucket) = grid.get(&(gx + dx_cell, gy + dy_cell)) else {
                            continue;
                        };
                        for &j in bucket {
                            if i == j {
                                continue;
                            }
                            let dx = xi - self.nodes[j].x;
                            let dy = yi - self.nodes[j].y;
                            let d2 = dx * dx + dy * dy;
                            if d2 > cell_size * cell_size * 2.2 {
                                continue;
                            }
                            let safe_d2 = d2.max(144.0);
                            let d = safe_d2.sqrt();
                            let rep = 1650.0 / safe_d2;
                            fx += (dx / d) * rep;
                            fy += (dy / d) * rep;
                        }
                    }
                }
                self.nodes[i].vx = (self.nodes[i].vx + fx) * 0.58;
                self.nodes[i].vy = (self.nodes[i].vy + fy) * 0.58;
            }

            for edge in &self.edges {
                if edge.from >= n || edge.to >= n || edge.from == edge.to {
                    continue;
                }
                let (ax, ay) = (self.nodes[edge.from].x, self.nodes[edge.from].y);
                let (bx, by) = (self.nodes[edge.to].x, self.nodes[edge.to].y);
                let dx = bx - ax;
                let dy = by - ay;
                let d = (dx * dx + dy * dy).sqrt().max(1.0);
                let pull = (d - 84.0) * 0.055;
                let px = (dx / d) * pull;
                let py = (dy / d) * pull;
                self.nodes[edge.from].vx += px;
                self.nodes[edge.from].vy += py;
                self.nodes[edge.to].vx -= px;
                self.nodes[edge.to].vy -= py;
            }

            let max_step = 42.0 * cooling;
            let soft_limit = spread * 2.4 + 320.0;
            for node in &mut self.nodes {
                let vx = node.vx.clamp(-max_step, max_step);
                let vy = node.vy.clamp(-max_step, max_step);
                node.x += vx;
                node.y += vy;
                // 圆形软约束，绝不使用矩形硬截断以免四角堆积
                let dist = (node.x * node.x + node.y * node.y).sqrt();
                if dist > soft_limit {
                    let scale = soft_limit / dist;
                    node.x *= scale;
                    node.y *= scale;
                }
            }
        }
    }

    pub fn is_neighbor(&self, a: usize, b: usize) -> bool {
        self.neighbors.get(a).is_some_and(|list| list.contains(&b))
    }
}

fn paint_chip(
    list: &mut DrawList,
    rect: Rect,
    active: bool,
    hovered: bool,
    accent: u32,
    p: &Palette,
) -> u32 {
    let bg = if active {
        theme::mix(accent, p.surface_elevated, 0.14)
    } else if hovered {
        p.surface_muted
    } else {
        p.background
    };
    let border = if active {
        accent
    } else if hovered {
        p.border_strong()
    } else {
        p.border
    };
    list.rect(rect, bg);
    list.rounded_border(rect, 0.0, border);
    if active {
        if accent == p.accent {
            p.accent_text()
        } else {
            p.foreground
        }
    } else if hovered {
        p.foreground
    } else {
        p.muted
    }
}

fn format_cutoff_date(ts: Option<u64>) -> Option<String> {
    let secs = ts? as i64;
    Utc.timestamp_opt(secs, 0)
        .single()
        .map(|dt| dt.format("%Y-%m-%d").to_string())
}

pub fn paint(list: &mut DrawList, area: Rect, state: &mut State, p: &Palette) {
    state.hits.clear();
    if area.width() < 200.0 || area.height() < 160.0 {
        return;
    }

    list.push_clip(area);
    list.rect(area, p.background);

    // 1. 顶部工具与筛选栏（方形利落边框 + 可横向滚轮滑动的库/标签筛选条）
    let toolbar = Rect::new(area.left, area.top, area.right, area.top + 44.0);
    list.rect(toolbar, p.surface);
    list.border_bottom(toolbar, p.border);

    let mut x = toolbar.left + 14.0;
    let ty = toolbar.top + 9.0;
    let btn_h = 26.0;

    list.icon_centered(
        Rect::new(x, ty, x + 18.0, ty + btn_h),
        Icon::WAYPOINTS,
        15.0,
        p.accent_text(),
    );
    x += 22.0;

    let graph_title = mochi_i18n::text("ui.workspace_graph.title");
    let title_w = text::measure(graph_title, TextStyle::Label);
    list.text(
        Rect::new(x, ty + 3.0, x + title_w + 4.0, ty + btn_h),
        graph_title,
        TextStyle::Label,
        p.foreground,
    );
    x += title_w + 10.0;

    let visible = state.visible_mask();
    let visible_count = visible.iter().filter(|&&v| v).count();
    let stats_text = mochi_i18n::message(
        "ui.workspace_graph.note_count",
        &[("count", visible_count.to_string())],
    );
    let stats_w = text::measure(&stats_text, TextStyle::Caption) + 4.0;
    if x + stats_w + 220.0 < toolbar.right {
        list.text(
            Rect::new(x, ty + 5.0, x + stats_w, ty + btn_h),
            &stats_text,
            TextStyle::Caption,
            p.muted,
        );
        x += stats_w + 10.0;
    }

    list.vline(x, ty + 4.0, ty + btn_h - 4.0, p.border);
    x += 10.0;

    // 孤立笔记开关
    let iso_label = mochi_i18n::text("ui.workspace_graph.filter.isolated");
    let iso_w = text::measure(iso_label, TextStyle::Caption) + 34.0;
    let iso_r = Rect::new(x, ty, x + iso_w, ty + btn_h);
    let iso_fg = paint_chip(
        list,
        iso_r,
        state.only_isolated,
        state.hover_hit == Some(Hit::ToggleIsolated),
        p.accent,
        p,
    );
    list.icon_centered(
        Rect::new(iso_r.left + 6.0, iso_r.top, iso_r.left + 20.0, iso_r.bottom),
        Icon::CIRCLE,
        11.0,
        iso_fg,
    );
    list.text(
        Rect::new(
            iso_r.left + 22.0,
            iso_r.top + 5.0,
            iso_r.right - 6.0,
            iso_r.bottom,
        ),
        iso_label,
        TextStyle::Caption,
        iso_fg,
    );
    state.hits.push((iso_r, Hit::ToggleIsolated));
    x = iso_r.right + 6.0;

    // 框选模式开关
    let box_label = mochi_i18n::text("ui.workspace_graph.mode.box_select");
    let box_w = text::measure(box_label, TextStyle::Caption) + 34.0;
    let box_r = Rect::new(x, ty, x + box_w, ty + btn_h);
    let box_fg = paint_chip(
        list,
        box_r,
        state.box_select_mode,
        state.hover_hit == Some(Hit::ToggleBoxSelect),
        p.accent,
        p,
    );
    list.icon_centered(
        Rect::new(box_r.left + 6.0, box_r.top, box_r.left + 20.0, box_r.bottom),
        Icon::SQUARE,
        11.0,
        box_fg,
    );
    list.text(
        Rect::new(
            box_r.left + 22.0,
            box_r.top + 5.0,
            box_r.right - 6.0,
            box_r.bottom,
        ),
        box_label,
        TextStyle::Caption,
        box_fg,
    );
    state.hits.push((box_r, Hit::ToggleBoxSelect));
    x = box_r.right + 6.0;

    // 刷新按钮
    let ref_r = Rect::new(x, ty, x + 26.0, ty + btn_h);
    let ref_fg = paint_chip(
        list,
        ref_r,
        false,
        state.hover_hit == Some(Hit::Refresh),
        p.accent,
        p,
    );
    list.icon_centered(ref_r, Icon::REFRESH_CW, 12.0, ref_fg);
    state.hits.push((ref_r, Hit::Refresh));
    x = ref_r.right + 10.0;

    list.vline(x, ty + 4.0, ty + btn_h - 4.0, p.border);
    x += 10.0;

    // 右侧可滚动库筛选 + 标签筛选区
    let filter_strip = Rect::new(
        x,
        toolbar.top,
        (toolbar.right - 12.0).max(x),
        toolbar.bottom,
    );
    state.toolbar_filter_rect = filter_strip;
    if filter_strip.width() > 48.0 {
        list.push_clip(filter_strip);
        let scroll = state.filter_scroll.max(0.0);
        let mut fx = filter_strip.left - scroll;

        let all_label = mochi_i18n::text("ui.workspace_graph.filter.all_libraries");
        let all_w = text::measure(all_label, TextStyle::Caption) + 20.0;
        let all_r = Rect::new(fx, ty, fx + all_w, ty + btn_h);
        if !all_r.intersect(&filter_strip).is_empty() {
            let fg = paint_chip(
                list,
                all_r,
                state.library_filter.is_none(),
                state.hover_hit == Some(Hit::LibraryFilter(None)),
                p.accent,
                p,
            );
            list.text_aligned(
                Rect::new(all_r.left, all_r.top + 5.0, all_r.right, all_r.bottom),
                all_label,
                TextStyle::Caption,
                fg,
                Align::Center,
            );
            state
                .hits
                .push((all_r.intersect(&filter_strip), Hit::LibraryFilter(None)));
        }
        fx = all_r.right + 6.0;

        for (idx, (lib_name, color)) in state.libraries.iter().enumerate() {
            let w = text::measure(lib_name, TextStyle::Caption) + 28.0;
            let r = Rect::new(fx, ty, fx + w, ty + btn_h);
            let clipped = r.intersect(&filter_strip);
            if !clipped.is_empty() {
                let active = state.library_filter == Some(idx);
                let hovered = state.hover_hit == Some(Hit::LibraryFilter(Some(idx)));
                let fg = paint_chip(list, r, active, hovered, *color, p);
                list.rect(
                    Rect::new(r.left + 8.0, r.top + 9.0, r.left + 15.0, r.top + 16.0),
                    *color,
                );
                list.text(
                    Rect::new(r.left + 20.0, r.top + 5.0, r.right - 6.0, r.bottom),
                    lib_name,
                    TextStyle::Caption,
                    if active { p.foreground } else { fg },
                );
                state.hits.push((
                    clipped,
                    Hit::LibraryFilter(if active { None } else { Some(idx) }),
                ));
            }
            fx = r.right + 6.0;
        }

        for (idx, tag) in state.tags.iter().take(8).enumerate() {
            let label = format!("#{tag}");
            let w = text::measure(&label, TextStyle::Caption) + 18.0;
            let r = Rect::new(fx, ty, fx + w, ty + btn_h);
            let clipped = r.intersect(&filter_strip);
            if !clipped.is_empty() {
                let active = state.tag_filter == Some(idx);
                let hit_val = Hit::TagFilter(if active { None } else { Some(idx) });
                let hovered = state.hover_hit == Some(hit_val.clone())
                    || state.hover_hit == Some(Hit::TagFilter(Some(idx)));
                let fg = paint_chip(list, r, active, hovered, p.accent, p);
                list.text(
                    Rect::new(r.left + 8.0, r.top + 5.0, r.right - 6.0, r.bottom),
                    &label,
                    TextStyle::Caption,
                    fg,
                );
                state.hits.push((clipped, hit_val));
            }
            fx = r.right + 6.0;
        }

        let content_w = (fx + scroll) - filter_strip.left;
        state.filter_max_scroll = ScrollState::new(content_w, filter_strip.width()).max_offset();
        state.filter_scroll =
            ScrollState::from_max(state.filter_max_scroll).clamp(state.filter_scroll);
        list.pop_clip();
    } else {
        state.filter_max_scroll = 0.0;
    }

    // 2. 底部时间轴 + 缩放控制栏
    let bottom_bar = Rect::new(area.left, area.bottom - 40.0, area.right, area.bottom);
    list.rect(bottom_bar, p.surface);
    list.hline(bottom_bar.left, bottom_bar.right, bottom_bar.top, p.border);

    // 右侧缩放控件组：[ - ] [ 100% ] [ + ] [ 适应 ]
    let zoom_y = bottom_bar.top + 8.0;
    let zoom_h = 24.0;
    let fit_btn = Rect::new(
        bottom_bar.right - 62.0,
        zoom_y,
        bottom_bar.right - 12.0,
        zoom_y + zoom_h,
    );
    let plus_btn = Rect::new(
        fit_btn.left - 30.0,
        zoom_y,
        fit_btn.left - 6.0,
        zoom_y + zoom_h,
    );
    let pct_btn = Rect::new(
        plus_btn.left - 52.0,
        zoom_y,
        plus_btn.left - 4.0,
        zoom_y + zoom_h,
    );
    let minus_btn = Rect::new(
        pct_btn.left - 28.0,
        zoom_y,
        pct_btn.left - 4.0,
        zoom_y + zoom_h,
    );

    let minus_fg = paint_chip(
        list,
        minus_btn,
        false,
        state.hover_hit == Some(Hit::ZoomOut),
        p.accent,
        p,
    );
    list.icon_centered(minus_btn, Icon::MINUS, 12.0, minus_fg);
    state.hits.push((minus_btn, Hit::ZoomOut));

    let current_zoom = if state.zoom <= 0.05 { 1.0 } else { state.zoom };
    let zoom_pct_text = format!("{}%", (current_zoom * 100.0).round() as usize);
    let pct_fg = paint_chip(
        list,
        pct_btn,
        false,
        state.hover_hit == Some(Hit::ZoomReset),
        p.accent,
        p,
    );
    list.text_aligned(
        Rect::new(
            pct_btn.left,
            pct_btn.top + 4.0,
            pct_btn.right,
            pct_btn.bottom,
        ),
        &zoom_pct_text,
        TextStyle::Caption,
        pct_fg,
        Align::Center,
    );
    state.hits.push((pct_btn, Hit::ZoomReset));

    let plus_fg = paint_chip(
        list,
        plus_btn,
        false,
        state.hover_hit == Some(Hit::ZoomIn),
        p.accent,
        p,
    );
    list.icon_centered(plus_btn, Icon::PLUS, 12.0, plus_fg);
    state.hits.push((plus_btn, Hit::ZoomIn));

    let fit_fg = paint_chip(
        list,
        fit_btn,
        false,
        state.hover_hit == Some(Hit::ZoomFit),
        p.accent,
        p,
    );
    list.text_aligned(
        Rect::new(
            fit_btn.left,
            fit_btn.top + 4.0,
            fit_btn.right,
            fit_btn.bottom,
        ),
        mochi_i18n::text("ui.workspace_graph.zoom_fit"),
        TextStyle::Caption,
        fit_fg,
        Align::Center,
    );
    state.hits.push((fit_btn, Hit::ZoomFit));

    // 左侧生长时间轴滑块
    list.text(
        Rect::new(
            bottom_bar.left + 14.0,
            bottom_bar.top + 11.0,
            bottom_bar.left + 84.0,
            bottom_bar.bottom - 6.0,
        ),
        mochi_i18n::text("ui.workspace_graph.timeline_label"),
        TextStyle::Caption,
        p.muted,
    );
    let ratio = state.timeline_ratio.clamp(0.0, 1.0);
    let cutoff_label = if let Some(date) = format_cutoff_date(state.cutoff_timestamp()) {
        format!("{date} · {}%", (ratio * 100.0).round() as usize)
    } else {
        mochi_i18n::message(
            "ui.workspace_graph.timeline_all",
            &[("percent", ((ratio * 100.0).round() as usize).to_string())],
        )
    };
    let label_w = text::measure(&cutoff_label, TextStyle::Caption).max(74.0) + 12.0;
    let track_right = (minus_btn.left - label_w - 16.0).max(bottom_bar.left + 140.0);
    let track = Rect::new(
        bottom_bar.left + 82.0,
        bottom_bar.top + 18.0,
        track_right,
        bottom_bar.top + 22.0,
    );
    state.timeline_rect = track;
    if track.width() > 24.0 {
        list.rect(track, p.surface_muted);
        let fill_w = track.width() * ratio;
        let fill_color = theme::mix(p.accent, p.foreground, 0.2);
        list.rect(
            Rect::new(track.left, track.top, track.left + fill_w, track.bottom),
            fill_color,
        );
        let knob_x = (track.left + fill_w).clamp(track.left, track.right);
        let knob = Rect::new(
            knob_x - 4.0,
            track.top - 5.0,
            knob_x + 4.0,
            track.bottom + 5.0,
        );
        let timeline_hovered = state.hover_hit == Some(Hit::TimelineBar);
        list.rect(
            knob,
            if timeline_hovered {
                p.accent
            } else {
                p.surface_elevated
            },
        );
        list.rounded_border(knob, 0.0, p.accent);
        state.hits.push((
            Rect::new(
                track.left - 6.0,
                bottom_bar.top + 4.0,
                track.right + 6.0,
                bottom_bar.bottom - 4.0,
            ),
            Hit::TimelineBar,
        ));
        list.text(
            Rect::new(
                track.right + 10.0,
                bottom_bar.top + 11.0,
                minus_btn.left - 8.0,
                bottom_bar.bottom - 6.0,
            ),
            &cutoff_label,
            TextStyle::Caption,
            p.muted,
        );
    }

    // 3. 绘制星图节点、边和按网格筛选的标签。
    let canvas = Rect::new(area.left, toolbar.bottom, area.right, bottom_bar.top);
    state.canvas_rect = canvas;
    if state.needs_auto_fit && canvas.width() >= 160.0 && canvas.height() >= 120.0 {
        state.fit_to_viewport(canvas);
        state.needs_auto_fit = false;
    }

    list.push_clip(canvas);

    let cx = canvas.left + canvas.width() * 0.5 + state.pan_x;
    let cy = canvas.top + canvas.height() * 0.5 + state.pan_y;
    let zoom = if state.zoom <= 0.05 { 1.0 } else { state.zoom };
    let to_screen = |node: &Node| -> (f32, f32) { (cx + node.x * zoom, cy + node.y * zoom) };

    let hovered_node = match state.hover_hit {
        Some(Hit::Node(idx)) if idx < state.nodes.len() => Some(idx),
        _ => None,
    };

    let base_edge_color = theme::mix(p.border, p.background, 0.22);
    let dim_edge_color = theme::mix(p.border, p.background, 0.68);

    // 3a. 先画普通边，再画高亮关联边
    for pass in 0..2 {
        for edge in &state.edges {
            if !visible.get(edge.from).copied().unwrap_or(false)
                || !visible.get(edge.to).copied().unwrap_or(false)
            {
                continue;
            }
            let highlighted = hovered_node.is_some_and(|h| edge.from == h || edge.to == h)
                || (!state.selected.is_empty()
                    && (state.selected.contains(&edge.from) || state.selected.contains(&edge.to)));
            if (pass == 1) != highlighted {
                continue;
            }
            let (x1, y1) = to_screen(&state.nodes[edge.from]);
            let (x2, y2) = to_screen(&state.nodes[edge.to]);
            let min_x = x1.min(x2);
            let max_x = x1.max(x2);
            let min_y = y1.min(y2);
            let max_y = y1.max(y2);
            if max_x < canvas.left - 8.0
                || min_x > canvas.right + 8.0
                || max_y < canvas.top - 8.0
                || min_y > canvas.bottom + 8.0
            {
                continue;
            }
            let (color, width) = if highlighted {
                let c = if hovered_node == Some(edge.from) {
                    state.nodes[edge.from].color
                } else if hovered_node == Some(edge.to) {
                    state.nodes[edge.to].color
                } else {
                    p.accent
                };
                (theme::mix(c, p.foreground, 0.15), 1.5)
            } else if hovered_node.is_some() {
                (dim_edge_color, 0.85)
            } else {
                (base_edge_color, 0.95)
            };
            list.line_seg((x1, y1), (x2, y2), color, width);
        }
    }

    // 3b. 绘制节点圆点与点击热区
    let zoom_sqrt = zoom.sqrt();
    for (idx, node) in state.nodes.iter().enumerate() {
        if !visible.get(idx).copied().unwrap_or(false) {
            continue;
        }
        let (sx, sy) = to_screen(node);
        let base_r = (4.2 + (node.link_count as f32).sqrt() * 1.45).clamp(4.2, 11.5);
        let sr = (base_r * zoom_sqrt).clamp(3.2, 15.0);
        if sx + sr < canvas.left - 16.0
            || sx - sr > canvas.right + 16.0
            || sy + sr < canvas.top - 16.0
            || sy - sr > canvas.bottom + 16.0
        {
            continue;
        }

        let is_selected = state.selected.contains(&idx);
        let is_hovered = hovered_node == Some(idx);
        let is_focus_neighbor = hovered_node.is_some_and(|h| state.is_neighbor(h, idx));
        let dimmed = hovered_node.is_some() && !is_hovered && !is_focus_neighbor && !is_selected;

        let fill = if dimmed {
            theme::mix(node.color, p.background, 0.72)
        } else {
            node.color
        };

        if is_hovered || is_selected {
            let halo_r = sr + 3.5;
            list.shape_border(
                Rect::new(sx - halo_r, sy - halo_r, sx + halo_r, sy + halo_r),
                true,
                1.6,
                if is_selected { p.accent } else { p.foreground },
            );
        } else if is_focus_neighbor || (node.link_count >= 5 && !dimmed) {
            let halo_r = sr + 2.2;
            list.shape_border(
                Rect::new(sx - halo_r, sy - halo_r, sx + halo_r, sy + halo_r),
                true,
                1.0,
                theme::mix(node.color, p.background, 0.45),
            );
        }

        list.circle(sx, sy, sr, fill);

        let hit_r = sr.max(7.5) + 3.5;
        state.hits.push((
            Rect::new(sx - hit_r, sy - hit_r, sx + hit_r, sy + hit_r),
            Hit::Node(idx),
        ));
    }

    // 3c. 优先绘制悬停、选中、近邻和枢纽节点的标签，用网格筛去重叠的普通标签。
    let mut label_grid: HashSet<(i32, i32)> = HashSet::new();
    let cell_w = 88.0_f32;
    let cell_h = 20.0_f32;

    let mut label_candidates: Vec<(usize, bool)> = Vec::new();
    let mut queued = vec![false; state.nodes.len()];
    if let Some(h) = hovered_node {
        if visible.get(h).copied().unwrap_or(false) {
            label_candidates.push((h, true));
            queued[h] = true;
        }
        if let Some(neighs) = state.neighbors.get(h) {
            for &nb in neighs {
                if nb < queued.len() && !queued[nb] && visible.get(nb).copied().unwrap_or(false) {
                    label_candidates.push((nb, true));
                    queued[nb] = true;
                }
            }
        }
    }
    for &sel in &state.selected {
        if sel < queued.len() && !queued[sel] && visible.get(sel).copied().unwrap_or(false) {
            label_candidates.push((sel, true));
            queued[sel] = true;
        }
    }
    for &idx in &state.node_order_by_degree {
        if idx < queued.len() && !queued[idx] && visible.get(idx).copied().unwrap_or(false) {
            label_candidates.push((idx, false));
            queued[idx] = true;
        }
    }

    let sparse_graph = visible_count <= 42;
    for (idx, force_show) in label_candidates {
        let node = &state.nodes[idx];
        if !force_show {
            if hovered_node.is_some() {
                // 悬停节点时跳过其余低优先级标签。
                continue;
            }
            if !sparse_graph {
                if zoom < 0.62 && node.link_count < 3 {
                    continue;
                }
                if zoom < 1.10 && node.link_count == 0 {
                    continue;
                }
            }
        }

        let (sx, sy) = to_screen(node);
        if sx < canvas.left + 28.0
            || sx > canvas.right - 28.0
            || sy < canvas.top + 12.0
            || sy > canvas.bottom - 26.0
        {
            continue;
        }

        let base_r = (4.2 + (node.link_count as f32).sqrt() * 1.45).clamp(4.2, 11.5);
        let sr = (base_r * zoom_sqrt).clamp(3.2, 15.0);
        let label_y = sy + sr + 3.0;
        let gx = (sx / cell_w).floor() as i32;
        let gy = (label_y / cell_h).floor() as i32;

        if !force_show && label_grid.contains(&(gx, gy)) {
            continue;
        }
        label_grid.insert((gx, gy));

        let max_w = if force_show { 156.0 } else { 104.0 };
        let shown = text::ellipsize(&node.title, TextStyle::Caption, max_w);
        let tw = text::measure(&shown, TextStyle::Caption).min(max_w);
        let text_rect = Rect::new(
            sx - tw * 0.5 - 4.0,
            label_y,
            sx + tw * 0.5 + 4.0,
            label_y + 17.0,
        );

        if force_show {
            list.rect_alpha(text_rect, p.background, 0.86);
        }
        list.text_aligned(
            text_rect,
            &shown,
            TextStyle::Caption,
            if force_show || node.link_count >= 3 {
                p.foreground
            } else {
                p.muted
            },
            Align::Center,
        );
    }

    // 3d. 方形框选框（仅在实际框选拖拽时存在）
    if let Some((x0, y0, x1, y1)) = state.marquee {
        let mr = Rect::new(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1));
        if mr.width() >= 2.0 || mr.height() >= 2.0 {
            list.rect_alpha(mr, p.accent, 0.10);
            list.rounded_border(mr, 0.0, p.accent);
        }
    }

    // 3e. 底部多选操作浮层 / 顶部轻量操作提示
    if !state.selected.is_empty() {
        let bar_w = 352.0;
        let bar_left = (canvas.left + (canvas.width() - bar_w) * 0.5).max(canvas.left + 12.0);
        let bar = Rect::new(
            bar_left,
            canvas.bottom - 46.0,
            (bar_left + bar_w).min(canvas.right - 12.0),
            canvas.bottom - 10.0,
        );
        list.rect(bar, p.surface_elevated);
        list.rounded_border(bar, 0.0, p.border_strong());

        let count_text = mochi_i18n::message(
            "ui.workspace_graph.selected_count",
            &[("count", state.selected.len().to_string())],
        );
        list.text(
            Rect::new(
                bar.left + 12.0,
                bar.top + 9.0,
                bar.left + 90.0,
                bar.bottom - 5.0,
            ),
            &count_text,
            TextStyle::Caption,
            p.foreground,
        );

        let ai_btn = Rect::new(
            bar.left + 92.0,
            bar.top + 5.0,
            bar.left + 210.0,
            bar.bottom - 5.0,
        );
        let ai_fg = paint_chip(
            list,
            ai_btn,
            true,
            state.hover_hit == Some(Hit::SendToAi),
            p.accent,
            p,
        );
        list.icon_centered(
            Rect::new(
                ai_btn.left + 6.0,
                ai_btn.top,
                ai_btn.left + 20.0,
                ai_btn.bottom,
            ),
            Icon::SPARKLES,
            12.0,
            ai_fg,
        );
        list.text(
            Rect::new(
                ai_btn.left + 22.0,
                ai_btn.top + 5.0,
                ai_btn.right - 4.0,
                ai_btn.bottom,
            ),
            mochi_i18n::text("ui.workspace_graph.send_to_ai"),
            TextStyle::Caption,
            ai_fg,
        );
        state.hits.push((ai_btn, Hit::SendToAi));

        let canvas_btn = Rect::new(
            ai_btn.right + 6.0,
            bar.top + 5.0,
            bar.right - 34.0,
            bar.bottom - 5.0,
        );
        let canvas_fg = paint_chip(
            list,
            canvas_btn,
            false,
            state.hover_hit == Some(Hit::CreateCanvas),
            p.accent,
            p,
        );
        list.text_aligned(
            Rect::new(
                canvas_btn.left,
                canvas_btn.top + 5.0,
                canvas_btn.right,
                canvas_btn.bottom,
            ),
            mochi_i18n::text("ui.workspace_graph.create_canvas"),
            TextStyle::Caption,
            canvas_fg,
            Align::Center,
        );
        state.hits.push((canvas_btn, Hit::CreateCanvas));

        let clear_btn = Rect::new(
            bar.right - 30.0,
            bar.top + 5.0,
            bar.right - 6.0,
            bar.bottom - 5.0,
        );
        if state.hover_hit == Some(Hit::ClearSelection) {
            list.rect(clear_btn, p.surface_muted);
        }
        list.icon_centered(clear_btn, Icon::X, 13.0, p.muted);
        state.hits.push((clear_btn, Hit::ClearSelection));
    } else if state.nodes.is_empty() {
        list.text_aligned(
            Rect::new(
                canvas.left + 24.0,
                canvas.top + canvas.height() * 0.5 - 12.0,
                canvas.right - 24.0,
                canvas.top + canvas.height() * 0.5 + 16.0,
            ),
            mochi_i18n::text("ui.workspace_graph.empty"),
            TextStyle::Body,
            p.muted,
            Align::Center,
        );
    } else {
        let hint = if state.box_select_mode {
            mochi_i18n::text("ui.workspace_graph.hint.box_select")
        } else {
            mochi_i18n::text("ui.workspace_graph.hint.default")
        };
        list.text(
            Rect::new(
                canvas.left + 14.0,
                canvas.top + 8.0,
                canvas.right - 14.0,
                canvas.top + 26.0,
            ),
            hint,
            TextStyle::Caption,
            p.muted,
        );
    }

    list.pop_clip();
    list.pop_clip();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme;

    fn sample_node(idx: usize, links: usize) -> Node {
        Node {
            path: PathBuf::from(format!("note-{idx}.md")),
            title: format!("笔记 {idx}"),
            library_name: "计算机通识".to_owned(),
            color: 0x4A6FA5,
            tags: vec!["Rust".to_owned()],
            link_count: links,
            timestamp: 1_700_000_000 + idx as u64 * 86_400,
            x: 0.0,
            y: 0.0,
            vx: 0.0,
            vy: 0.0,
        }
    }

    #[test]
    fn spatial_force_layout_avoids_rectangular_corner_clumping() {
        let mut state = State {
            libraries: vec![("计算机通识".to_owned(), 0x4A6FA5)],
            nodes: (0..120).map(|i| sample_node(i, i % 4)).collect(),
            edges: (0..80)
                .map(|i| Edge {
                    from: i,
                    to: (i * 3 + 7) % 120,
                })
                .collect(),
            ..Default::default()
        };
        state.reset();
        state.relax_force_layout();

        let corner_clumped = state
            .nodes
            .iter()
            .filter(|n| n.x.abs() >= 639.0 && n.y.abs() >= 419.0)
            .count();
        assert_eq!(corner_clumped, 0);
    }

    #[test]
    fn zoom_at_keeps_world_point_stationary_under_cursor() {
        let mut state = State::default();
        state.canvas_rect = Rect::new(100.0, 50.0, 900.0, 650.0);
        state.zoom = 1.0;
        state.pan_x = 20.0;
        state.pan_y = -15.0;

        let ax = 350.0;
        let ay = 260.0;
        let cx0 = state.canvas_rect.left + state.canvas_rect.width() * 0.5 + state.pan_x;
        let cy0 = state.canvas_rect.top + state.canvas_rect.height() * 0.5 + state.pan_y;
        let wx0 = (ax - cx0) / state.zoom;
        let wy0 = (ay - cy0) / state.zoom;

        assert!(state.zoom_at(ax, ay, 1.5));
        let cx1 = state.canvas_rect.left + state.canvas_rect.width() * 0.5 + state.pan_x;
        let cy1 = state.canvas_rect.top + state.canvas_rect.height() * 0.5 + state.pan_y;
        let wx1 = (ax - cx1) / state.zoom;
        let wy1 = (ay - cy1) / state.zoom;

        assert!((wx0 - wx1).abs() < 0.01);
        assert!((wy0 - wy1).abs() < 0.01);
    }

    #[test]
    fn dense_graph_declutters_overlapping_labels_when_zoomed_out() {
        let mut state = State {
            libraries: vec![("库A".to_owned(), 0x4A6FA5)],
            nodes: (0..100)
                .map(|i| sample_node(i, if i < 3 { 6 } else { 0 }))
                .collect(),
            ..Default::default()
        };
        state.reset();
        state.relax_force_layout();
        state.needs_auto_fit = false;
        state.zoom = 0.55;

        let mut list = DrawList::new();
        let p = theme::tokens().palette(false);
        paint(&mut list, Rect::new(0.0, 0.0, 1000.0, 700.0), &mut state, p);

        let text_cmds = list
            .cmds()
            .iter()
            .filter(|c| matches!(c, crate::ui::draw::DrawCmd::Text { .. }))
            .count();
        // Toolbar + bottom bar + top hubs only, never 100+ overlapping node labels
        assert!(
            text_cmds < 30,
            "expected decluttered labels, got {text_cmds}"
        );
    }
}

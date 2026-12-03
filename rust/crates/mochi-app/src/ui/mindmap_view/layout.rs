//! 思维导图的树形几何、工具栏和命中区域。

use super::super::{draw::TextStyle, layout::Rect, measurement, text::Emphasis};
use super::{
    state::{build_tree_with_edit, DropPlacement, State, TreeNode},
    Hit,
};
use crate::ui::interaction::hit_region;

const NODE_GAP_X: f32 = 60.0;
const NODE_GAP_Y: f32 = 22.0;
const MIN_CHILD_WIDTH: f32 = 84.0;
const MAX_CHILD_WIDTH: f32 = 250.0;
const MIN_ROOT_WIDTH: f32 = 104.0;
const MAX_ROOT_WIDTH: f32 = 280.0;
const CHILD_HORIZONTAL_PADDING: f32 = 32.0;
const ROOT_HORIZONTAL_PADDING: f32 = 40.0;
const ROOT_HEIGHT: f32 = 48.0;
const CHILD_HEIGHT: f32 = 40.0;
const TOOLBAR_BUTTON_HEIGHT: f32 = 32.0;
const TOOLBAR_BUTTON_GAP: f32 = 4.0;
const TOOLBAR_PADDING_X: f32 = 8.0;
const TOOLBAR_PADDING_Y: f32 = 8.0;
const TOOLBAR_EDGE_INSET: f32 = 16.0;
const TOOLBAR_MAX_WIDTH: f32 = 506.0;

#[derive(Debug, Clone, Default)]
pub struct Layout {
    /// 完整画布区域；节点和视口变换均使用这套屏幕坐标。
    pub body: Rect,
    /// 底部居中的悬浮工具栏背景区域。
    pub toolbar: Rect,
    pub entries: Vec<(Rect, Hit)>,
    /// 可见节点按 DFS 顺序排列，`Hit::Node(i)` 引用此向量。
    pub nodes: Vec<NodeLayout>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NodeLayout {
    pub path: Vec<usize>,
    pub parent: Option<Vec<usize>>,
    pub title: String,
    pub display_title: String,
    pub link: Option<String>,
    pub rect: Rect,
    pub world_rect: Rect,
    pub depth: usize,
    /// -1 为左分支，1 为右分支，根为 0。
    pub side: i8,
    pub folded: bool,
    pub child_count: usize,
}

/// 根据现有文档计算绘图区、工具条和点击热区。
pub fn layout(state: &State, area: Rect) -> Layout {
    if area.is_empty() {
        return Layout::default();
    }
    let body = area;
    let mut entries = vec![(body, Hit::Surface)];

    let mut nodes = build_tree_with_edit(&state.document, state.editing.as_ref())
        .map(|tree| world_layout(&tree))
        .unwrap_or_default();
    for node in &mut nodes {
        node.rect = screen_rect(body, state, node.world_rect);
    }
    for (index, node) in nodes.iter().enumerate() {
        let hit_rect = node.rect.intersect(&body);
        if !hit_rect.is_empty() {
            entries.push((hit_rect, Hit::Node(index)));
        }
        if node.link.is_some()
            && state
                .editing
                .as_ref()
                .is_none_or(|edit| edit.path != node.path)
        {
            let link_rect = link_badge_rect(node, state.view.zoom as f32).intersect(&body);
            if !link_rect.is_empty() {
                entries.push((link_rect, Hit::NodeLink(index)));
            }
        }
    }
    for (index, node) in nodes.iter().enumerate() {
        if node.child_count > 0 {
            let hit_rect = fold_rect(node, state.view.zoom as f32).intersect(&body);
            if !hit_rect.is_empty() {
                entries.push((hit_rect, Hit::FoldNode(index)));
            }
        }
    }

    let (toolbar, buttons) = toolbar_layout(area);
    // 先放面板遮罩，再放按钮；工具栏空隙也不会点穿到其下方的节点。
    entries.push((toolbar, Hit::Toolbar));
    entries.extend(buttons);

    Layout {
        body,
        toolbar,
        entries,
        nodes,
    }
}

/// 给视口适配和节点 reveal 使用的可视内容区，避开画布顶部提示和悬浮工具栏。
pub(crate) fn content_area(body: Rect) -> Rect {
    let toolbar_height = toolbar_height(body.width());
    let top = (body.top + 48.0).min(body.bottom);
    let bottom = (body.bottom - toolbar_height - 32.0).max(top);
    Rect::new(body.left, top, body.right, bottom)
}

/// 返回节点末端的折叠圆形按钮屏幕矩形。`side == 0` 的根节点按钮在右侧。
pub(super) fn fold_rect(node: &NodeLayout, zoom: f32) -> Rect {
    let scale = zoom.max(0.0);
    let diameter = 18.0 * scale;
    let gap = 6.0 * scale;
    let left = if node.side < 0 {
        node.rect.left - gap - diameter
    } else {
        node.rect.right + gap
    };
    Rect::from_size(
        left,
        (node.rect.top + node.rect.bottom - diameter) / 2.0,
        diameter,
        diameter,
    )
}

pub(super) fn link_badge_rect(node: &NodeLayout, zoom: f32) -> Rect {
    let scale = zoom.clamp(0.45, 2.5);
    let size = (20.0 * scale).min(node.rect.height() * 0.78);
    let inset = 8.0 * scale;
    Rect::from_size(
        (node.rect.right - inset - size).max(node.rect.left),
        (node.rect.top + node.rect.bottom - size) * 0.5,
        size,
        size,
    )
}

/// 返回正在原位编辑节点的圆角外框矩形和内部 `TextField` 文本输入矩形。
pub fn editing_box_and_input_rect(state: &State, layout: &Layout) -> Option<(Rect, Rect)> {
    let edit = state.editing.as_ref()?;
    let node = layout.nodes.iter().find(|n| n.path == edit.path)?;
    let min_w = node.world_rect.width().max(node.rect.width()).max(96.0);
    let nat_h = edit.field.multiline_height((min_w - 12.0).max(48.0));
    let min_h = node
        .world_rect
        .height()
        .max(node.rect.height())
        .max(nat_h + 4.0);
    let (cx, cy) = super::center(node.rect);
    let box_rect = if node.rect.width() + 0.5 >= min_w && node.rect.height() + 0.5 >= min_h {
        node.rect
    } else {
        Rect::from_size(cx - min_w * 0.5, cy - min_h * 0.5, min_w, min_h)
    };
    let pad_x = 6.0;
    let inner_w = (box_rect.width() - pad_x * 2.0).max(32.0);
    let field_h = edit.field.multiline_height(inner_w);
    let top_offset = ((box_rect.height() - field_h) * 0.5).max(1.0);
    let input_rect = Rect::new(
        box_rect.left + pad_x,
        box_rect.top + top_offset,
        box_rect.right - pad_x,
        (box_rect.bottom - 1.0).max(box_rect.top + top_offset + 16.0),
    );
    Some((box_rect, input_rect))
}

/// 检测指针所在的可重挂载目标父节点（自动排除自身、子孙节点及无变化的原父节点）。
pub fn hit_reparent_target(
    layout: &Layout,
    state: &State,
    source_path: &[usize],
    x: f32,
    y: f32,
) -> Option<(Vec<usize>, Option<mochi_core::mindmap::NodePosition>)> {
    match hit_drop_placement(layout, state, source_path, x, y)? {
        DropPlacement::IntoParent(parent, side) => Some((parent, side)),
        DropPlacement::BeforeNode(_) | DropPlacement::AfterNode(_) => None,
    }
}

/// 检测指针所在的拖拽放置目标：节点上/下边缘 28% 带触发同级调序（`BeforeNode`/`AfterNode`），
/// 节点中部触发挂载为子节点（`IntoParent`）。
pub fn hit_drop_placement(
    layout: &Layout,
    state: &State,
    source_path: &[usize],
    x: f32,
    y: f32,
) -> Option<DropPlacement> {
    if source_path.is_empty() {
        return None;
    }
    let node = hit_region(layout.nodes.iter().rev(), x, y, |node| {
        super::painting::expand(node.rect, 10.0)
    })?;
    if node.path == source_path || node.path.starts_with(source_path) {
        return None;
    }
    if node.path.is_empty() {
        let side = if x < (node.rect.left + node.rect.right) * 0.5 {
            mochi_core::mindmap::NodePosition::Left
        } else {
            mochi_core::mindmap::NodePosition::Right
        };
        if source_path.len() == 1 && state.document.node_position(source_path) == Some(side) {
            return None;
        }
        return Some(DropPlacement::IntoParent(Vec::new(), Some(side)));
    }

    let band = (node.rect.height() * 0.28).clamp(8.0, 16.0);
    let same_parent = source_path.len() == node.path.len()
        && source_path[..source_path.len() - 1] == node.path[..node.path.len() - 1];
    let same_side =
        state.document.node_position(source_path) == state.document.node_position(&node.path);

    if y <= node.rect.top + band {
        if same_parent
            && same_side
            && source_path.last().copied().unwrap_or(0) + 1
                == node.path.last().copied().unwrap_or(0)
        {
            return None;
        }
        return Some(DropPlacement::BeforeNode(node.path.clone()));
    }
    if y >= node.rect.bottom - band {
        if same_parent
            && same_side
            && node.path.last().copied().unwrap_or(0) + 1
                == source_path.last().copied().unwrap_or(0)
        {
            return None;
        }
        return Some(DropPlacement::AfterNode(node.path.clone()));
    }

    if source_path.len() > 1 && node.path.as_slice() == &source_path[..source_path.len() - 1] {
        return None;
    }
    Some(DropPlacement::IntoParent(node.path.clone(), None))
}

/// 思维导图的根节点更醒目，其余节点沿用紧凑的 14px 标签样式。
pub(super) fn node_text_style(depth: usize) -> TextStyle {
    if depth == 0 {
        TextStyle::Large
    } else {
        TextStyle::Label
    }
}

/// 计算不依赖视口的世界坐标布局，供 `fit_to_content` 和实际绘制共用。
pub(super) fn world_layout(tree: &TreeNode) -> Vec<NodeLayout> {
    let mut max_widths = Vec::new();
    collect_widths(tree, 0, &mut max_widths);
    let mut centers = Vec::with_capacity(max_widths.len());
    let mut distance = 0.0;
    for depth in 0..max_widths.len() {
        if depth > 0 {
            distance += (max_widths[depth - 1] + max_widths[depth]) / 2.0 + NODE_GAP_X;
        }
        centers.push(distance);
    }
    let anchors: Vec<_> = centers
        .iter()
        .enumerate()
        .map(|(depth, center)| {
            if depth == 0 {
                0.0
            } else {
                *center - max_widths[depth] / 2.0
            }
        })
        .collect();
    let mut output = Vec::new();
    add_node(tree, None, 0, 0, 0.0, &anchors, &mut output);

    // 根节点的子树分列放在左右两侧，并分别以根节点的水平中线为中心。
    if !tree.children.is_empty() {
        output.truncate(1);
        let right: Vec<_> = tree
            .children
            .iter()
            .enumerate()
            .filter(|(i, node)| {
                node.position == Some(mochi_core::mindmap::NodePosition::Right)
                    || (node.position.is_none() && *i % 2 == 0)
            })
            .map(|(_, n)| n)
            .collect();
        let left: Vec<_> = tree
            .children
            .iter()
            .enumerate()
            .filter(|(i, node)| {
                node.position == Some(mochi_core::mindmap::NodePosition::Left)
                    || (node.position.is_none() && *i % 2 == 1)
            })
            .map(|(_, n)| n)
            .collect();
        for (side, group) in [(1i8, right), (-1i8, left)] {
            let total = group
                .iter()
                .map(|node| subtree_height(node, 1))
                .sum::<f32>()
                + NODE_GAP_Y * group.len().saturating_sub(1) as f32;
            let mut top = -total / 2.0;
            for child in group {
                let height = subtree_height(child, 1);
                let center_y = top + height / 2.0;
                add_node(
                    child,
                    Some(tree.path.clone()),
                    1,
                    side,
                    center_y,
                    &anchors,
                    &mut output,
                );
                top += height + NODE_GAP_Y;
            }
        }
    }
    // 左右分支使用不同的生成顺序，恢复为稳定路径对应的 DFS 顺序，保证 Hit 序号可重映射。
    output.sort_by(|left, right| left.path.cmp(&right.path));
    output
}

fn collect_widths(node: &TreeNode, depth: usize, widths: &mut Vec<f32>) {
    if widths.len() <= depth {
        widths.resize(depth + 1, 0.0);
    }
    widths[depth] = widths[depth].max(node_width(&node.title, depth, node.link.is_some()));
    for child in &node.children {
        collect_widths(child, depth + 1, widths);
    }
}

fn node_width(title: &str, depth: usize, has_link: bool) -> f32 {
    let display_title = wrap_title_at_depth(title, depth);
    let max_line = display_title
        .split('\n')
        .map(|line| measure_text_width(line, node_text_style(depth)))
        .fold(0.0, f32::max);
    let link_extra = if has_link { 24.0 } else { 0.0 };
    let (padding, min_width, max_width) = if depth == 0 {
        (
            ROOT_HORIZONTAL_PADDING,
            MIN_ROOT_WIDTH,
            MAX_ROOT_WIDTH + link_extra,
        )
    } else {
        (
            CHILD_HORIZONTAL_PADDING,
            MIN_CHILD_WIDTH,
            MAX_CHILD_WIDTH + link_extra,
        )
    };
    (max_line + padding + link_extra).clamp(min_width, max_width)
}

fn wrap_title_at_depth(title: &str, depth: usize) -> String {
    let style = node_text_style(depth);
    let (max_width, _, _) = if depth == 0 {
        (
            MAX_ROOT_WIDTH - ROOT_HORIZONTAL_PADDING,
            MIN_ROOT_WIDTH,
            MAX_ROOT_WIDTH,
        )
    } else {
        (
            MAX_CHILD_WIDTH - CHILD_HORIZONTAL_PADDING,
            MIN_CHILD_WIDTH,
            MAX_CHILD_WIDTH,
        )
    };
    let mut lines = Vec::new();
    for source_line in title.split('\n') {
        if source_line.is_empty() {
            lines.push(String::new());
            continue;
        }
        lines.extend(wrap_line(source_line, style, max_width));
    }
    lines.join("\n")
}

pub(super) fn wrap_line(source: &str, style: TextStyle, max_width: f32) -> Vec<String> {
    if let Some(shape) = measurement::shape(source, style, Emphasis::None) {
        let clusters = shape
            .clusters
            .iter()
            .filter_map(|cluster| {
                source
                    .get(cluster.start..cluster.end)
                    .map(|text| (text.to_owned(), cluster.advance))
            })
            .collect();
        wrap_clusters(clusters, style, max_width)
    } else {
        wrap_fallback_line(source, style, max_width)
    }
}

pub(super) fn wrap_fallback_line(source: &str, style: TextStyle, max_width: f32) -> Vec<String> {
    let mut clusters: Vec<(String, f32)> = Vec::new();
    for ch in source.chars() {
        let advance_em = style.advance_em(ch);
        let advance = advance_em * style.font_size();
        if let Some((text, width)) = clusters.last_mut() {
            let previous = text.chars().last();
            if advance_em == 0.0
                || ch == '\u{200d}'
                || previous == Some('\u{200d}')
                || joins_regional_indicators(text, ch)
            {
                text.push(ch);
                *width += advance;
                continue;
            }
        }
        clusters.push((ch.to_string(), advance));
    }
    wrap_clusters(clusters, style, max_width)
}

fn wrap_clusters(clusters: Vec<(String, f32)>, style: TextStyle, max_width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line: Vec<(String, f32)> = Vec::new();
    let mut width = 0.0;
    for (text, advance) in clusters {
        if !line.is_empty() && width + advance > max_width {
            if let Some(space) = line
                .iter()
                .rposition(|(cluster, _)| cluster.chars().all(char::is_whitespace))
            {
                let prefix = clusters_text(&line[..space]);
                if !prefix.is_empty() {
                    lines.push(prefix.trim_end().to_owned());
                }
                line = line[space + 1..].to_vec();
                width = measure_text_width(&clusters_text(&line), style);
            } else {
                lines.push(clusters_text(&line).trim_end().to_owned());
                line.clear();
                width = 0.0;
            }

            // A carried suffix can itself be a long unbroken word. Keep the old
            // cluster-level hard wrap when the next cluster would still overflow.
            if !line.is_empty() && width + advance > max_width {
                lines.push(clusters_text(&line).trim_end().to_owned());
                line.clear();
                width = 0.0;
            }
        }
        if !text.chars().all(char::is_whitespace) || !line.is_empty() {
            line.push((text, advance));
            width += advance;
        }
    }
    lines.push(clusters_text(&line).trim_end().to_owned());
    lines
}

fn clusters_text(clusters: &[(String, f32)]) -> String {
    clusters
        .iter()
        .map(|(text, _)| text.as_str())
        .collect::<String>()
}

fn joins_regional_indicators(cluster: &str, ch: char) -> bool {
    is_regional_indicator(ch)
        && cluster.chars().count() == 1
        && cluster.chars().next().is_some_and(is_regional_indicator)
}

fn is_regional_indicator(ch: char) -> bool {
    matches!(ch as u32, 0x1F1E6..=0x1F1FF)
}

fn measure_text_width(text: &str, style: TextStyle) -> f32 {
    measurement::shape(text, style, Emphasis::None)
        .map(|shape| shape.width)
        .unwrap_or_else(|| {
            text.chars()
                .map(|ch| style.advance_em(ch) * style.font_size())
                .sum()
        })
}

fn node_height(display_title: &str, depth: usize) -> f32 {
    let base = if depth == 0 {
        ROOT_HEIGHT
    } else {
        CHILD_HEIGHT
    };
    base + node_text_style(depth).line_height()
        * display_title.split('\n').count().saturating_sub(1) as f32
}

fn subtree_height(node: &TreeNode, depth: usize) -> f32 {
    let display_title = wrap_title_at_depth(&node.title, depth);
    if node.children.is_empty() {
        return node_height(&display_title, depth);
    }
    let children = node
        .children
        .iter()
        .map(|child| subtree_height(child, depth + 1))
        .sum::<f32>()
        + NODE_GAP_Y * node.children.len().saturating_sub(1) as f32;
    node_height(&display_title, depth).max(children)
}

fn add_node(
    node: &TreeNode,
    parent: Option<Vec<usize>>,
    depth: usize,
    side: i8,
    center_y: f32,
    anchors: &[f32],
    output: &mut Vec<NodeLayout>,
) {
    let display_title = wrap_title_at_depth(&node.title, depth);
    let width = node_width(&node.title, depth, node.link.is_some());
    let height = node_height(&display_title, depth);
    let left = if depth == 0 {
        -width / 2.0
    } else if side < 0 {
        -anchors[depth] - width
    } else {
        anchors[depth]
    };
    let world_rect = Rect::from_size(left, center_y - height / 2.0, width, height);
    output.push(NodeLayout {
        path: node.path.clone(),
        parent,
        title: node.title.clone(),
        display_title,
        link: node.link.clone(),
        rect: world_rect,
        world_rect,
        depth,
        side,
        folded: node.folded,
        child_count: node.child_count,
    });
    if node.children.is_empty() {
        return;
    }
    let total = node
        .children
        .iter()
        .map(|child| subtree_height(child, depth + 1))
        .sum::<f32>()
        + NODE_GAP_Y * node.children.len().saturating_sub(1) as f32;
    let mut top = center_y - total / 2.0;
    for child in &node.children {
        let child_height = subtree_height(child, depth + 1);
        let child_center = top + child_height / 2.0;
        add_node(
            child,
            Some(node.path.clone()),
            depth + 1,
            side,
            child_center,
            anchors,
            output,
        );
        top += child_height + NODE_GAP_Y;
    }
}

fn toolbar_controls() -> [(Hit, f32); 12] {
    [
        (Hit::AddChild, 32.0),
        (Hit::AddSibling, 32.0),
        (Hit::Rename, 32.0),
        (Hit::LinkNode, 32.0),
        (Hit::ToggleFold, 32.0),
        (Hit::Delete, 32.0),
        (Hit::Undo, 32.0),
        (Hit::Redo, 32.0),
        (Hit::ZoomOut, 32.0),
        (Hit::ZoomIn, 32.0),
        (Hit::ResetZoom, 52.0),
        (Hit::FitContent, 32.0),
    ]
}

fn toolbar_rows(area_width: f32) -> Vec<Vec<(Hit, f32)>> {
    let max_panel_width = (area_width - 2.0 * TOOLBAR_EDGE_INSET).clamp(0.0, TOOLBAR_MAX_WIDTH);
    let max_row_width = (max_panel_width - 2.0 * TOOLBAR_PADDING_X).max(0.0);
    let controls = toolbar_controls();
    let one_row = toolbar_row_width(&controls);
    if one_row <= max_row_width {
        return vec![controls.to_vec()];
    }

    // Keep the editing and zoom actions in balanced groups at common narrow sizes.
    let edit_width = toolbar_row_width(&controls[..8]);
    if max_row_width >= edit_width {
        return vec![controls[..8].to_vec(), controls[8..].to_vec()];
    }
    if max_row_width >= toolbar_row_width(&controls[..6])
        && max_row_width >= toolbar_row_width(&controls[6..])
    {
        return vec![controls[..6].to_vec(), controls[6..].to_vec()];
    }

    // Smaller viewports need additional rows; keep every control visible.
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut row_width = 0.0;
    for (hit, natural_width) in controls {
        let width = natural_width.min(max_row_width);
        let gap = if row.is_empty() {
            0.0
        } else {
            TOOLBAR_BUTTON_GAP
        };
        if !row.is_empty() && row_width + gap + width > max_row_width {
            rows.push(std::mem::take(&mut row));
            row_width = 0.0;
        }
        let gap = if row.is_empty() {
            0.0
        } else {
            TOOLBAR_BUTTON_GAP
        };
        row.push((hit, width));
        row_width += gap + width;
    }
    if !row.is_empty() {
        rows.push(row);
    }
    rows
}

fn toolbar_row_width(row: &[(Hit, f32)]) -> f32 {
    row.iter().map(|(_, width)| *width).sum::<f32>()
        + row.len().saturating_sub(1) as f32 * TOOLBAR_BUTTON_GAP
}

fn toolbar_height(area_width: f32) -> f32 {
    let rows = toolbar_rows(area_width);
    2.0 * TOOLBAR_PADDING_Y
        + rows.len() as f32 * TOOLBAR_BUTTON_HEIGHT
        + rows.len().saturating_sub(1) as f32 * TOOLBAR_BUTTON_GAP
}

fn toolbar_layout(area: Rect) -> (Rect, Vec<(Rect, Hit)>) {
    let rows = toolbar_rows(area.width());
    let content_width = rows
        .iter()
        .map(|row| toolbar_row_width(row))
        .fold(0.0, f32::max);
    let max_panel_width = (area.width() - 2.0 * TOOLBAR_EDGE_INSET).clamp(0.0, TOOLBAR_MAX_WIDTH);
    let panel_width = (content_width + 2.0 * TOOLBAR_PADDING_X).min(max_panel_width);
    let toolbar_height = toolbar_height(area.width());
    let toolbar_top = (area.bottom - TOOLBAR_EDGE_INSET - toolbar_height).max(area.top);
    let toolbar = Rect::from_size(
        (area.left + area.right - panel_width) / 2.0,
        toolbar_top,
        panel_width,
        toolbar_height,
    );

    let mut buttons = Vec::new();
    for (row_index, row) in rows.iter().enumerate() {
        let width = toolbar_row_width(row);
        let mut x = toolbar.left + ((toolbar.width() - width) / 2.0).max(0.0);
        let y = toolbar.top
            + TOOLBAR_PADDING_Y
            + row_index as f32 * (TOOLBAR_BUTTON_HEIGHT + TOOLBAR_BUTTON_GAP);
        for (hit, button_width) in row {
            buttons.push((
                Rect::from_size(x, y, *button_width, TOOLBAR_BUTTON_HEIGHT),
                *hit,
            ));
            x += *button_width + TOOLBAR_BUTTON_GAP;
        }
    }
    (toolbar, buttons)
}

fn screen_rect(body: Rect, state: &State, world: Rect) -> Rect {
    let cx = (body.left + body.right) / 2.0;
    let cy = (body.top + body.bottom) / 2.0;
    let left = cx + ((world.left as f64 - state.view.x) * state.view.zoom) as f32;
    let top = cy + ((world.top as f64 - state.view.y) * state.view.zoom) as f32;
    Rect::from_size(
        left,
        top,
        world.width() * state.view.zoom as f32,
        world.height() * state.view.zoom as f32,
    )
}

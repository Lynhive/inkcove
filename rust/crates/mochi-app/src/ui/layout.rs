//! 节点放在 arena，父子只存下标。只实现外壳需要的 Fixed/Grow 和交叉轴拉伸，不支持 wrap。

use std::ops::Range;

/// 节点句柄。裸 `usize` 会和行号、子节点下标混作一谈，包一层让类型系统挡住。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(usize);

impl NodeId {
    /// 根节点恒为 0，`Tree::new` 保证首个插入的节点即根节点。
    pub const ROOT: NodeId = NodeId(0);
}

/// 主轴方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Row,
    Column,
}

/// 单轴尺寸。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Size {
    /// 固定像素。
    Fixed(f32),
    /// 按权重瓜分剩余空间。权重相同即等分。
    Grow(f32),
}

impl Size {
    fn fixed_part(self) -> f32 {
        match self {
            Size::Fixed(v) => v,
            Size::Grow(_) => 0.0,
        }
    }

    fn weight(self) -> f32 {
        match self {
            Size::Fixed(_) => 0.0,
            Size::Grow(w) => w.max(0.0),
        }
    }
}

/// 四边内边距。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Edges {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Edges {
    pub const ZERO: Edges = Edges {
        left: 0.0,
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
    };

    pub const fn xy(x: f32, y: f32) -> Self {
        Edges {
            left: x,
            top: y,
            right: x,
            bottom: y,
        }
    }
}

/// 定位方式。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Position {
    /// 参与主轴分配，占据空间。
    Flow,
    /// 脱离流，相对父节点内容区按四边偏移定位，对应 CSS 的 `position: absolute`。
    ///
    /// 主布局里确实有三个元素需要它：
    /// 两条拖动手柄压在相邻面板的边缘上，
    /// 标题栏的 AI 按钮要躲开 Windows 的窗口控制按钮。
    /// 用 flow 排是排不出「压在边界上」这个效果的。
    Overlay {
        left: Option<f32>,
        top: Option<f32>,
        right: Option<f32>,
        bottom: Option<f32>,
    },
}

impl Position {
    /// 四边全给，等于拉满父内容区。
    /// 分栏拖动手柄要用（`z-10` 压在两栏之间），分栏视图搬过来时接上。
    #[allow(dead_code)]
    pub const fn inset(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Position::Overlay {
            left: Some(left),
            top: Some(top),
            right: Some(right),
            bottom: Some(bottom),
        }
    }
}

/// 布局样式。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// 子节点沿哪个轴排列。叶子节点无所谓。
    pub axis: Axis,
    pub position: Position,
    pub width: Size,
    pub height: Size,
    pub padding: Edges,
    /// 子节点之间的间距。
    pub gap: f32,
    /// 主轴最小尺寸。`Grow` 被压缩至 0 之前会保留此下限，
    /// 对应 CSS 里到处写的 `min-w-0` 的反面：编辑器列可以被挤扁，但侧栏不行。
    pub min_width: f32,
    pub min_height: f32,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            axis: Axis::Column,
            position: Position::Flow,
            width: Size::Grow(1.0),
            height: Size::Grow(1.0),
            padding: Edges::ZERO,
            gap: 0.0,
            min_width: 0.0,
            min_height: 0.0,
        }
    }
}

impl Style {
    pub fn row() -> Self {
        Style {
            axis: Axis::Row,
            ..Default::default()
        }
    }

    pub fn column() -> Self {
        Style {
            axis: Axis::Column,
            ..Default::default()
        }
    }

    pub fn w(mut self, size: Size) -> Self {
        self.width = size;
        self
    }

    pub fn h(mut self, size: Size) -> Self {
        self.height = size;
        self
    }

    pub fn padding(mut self, e: Edges) -> Self {
        self.padding = e;
        self
    }

    pub fn gap(mut self, g: f32) -> Self {
        self.gap = g;
        self
    }

    pub fn min_w(mut self, v: f32) -> Self {
        self.min_width = v;
        self
    }

    /// 主轴最小尺寸的纵向版本。与 `min_w` 成对，横排面板用不上但竖排列表要
    /// （工具条/状态栏被挤到 0 高会让整列内容错位）。
    #[allow(dead_code)]
    pub fn min_h(mut self, v: f32) -> Self {
        self.min_height = v;
        self
    }

    pub fn overlay(mut self, position: Position) -> Self {
        self.position = position;
        self
    }

    fn is_overlay(&self) -> bool {
        matches!(self.position, Position::Overlay { .. })
    }
}

/// 矩形，采用左上闭、右下开区间。命中测试使用 `left <= x < right`，
/// 相邻两个面板的边界像素才不会同时命中两边。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    pub const ZERO: Rect = Rect {
        left: 0.0,
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
    };

    pub fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn from_size(left: f32, top: f32, width: f32, height: f32) -> Self {
        Rect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    pub fn width(&self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    pub fn height(&self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn is_empty(&self) -> bool {
        self.width() <= 0.0 || self.height() <= 0.0
    }

    /// 收缩四边，得到内容区。
    pub fn inset(&self, e: Edges) -> Rect {
        Rect {
            left: self.left + e.left,
            top: self.top + e.top,
            right: (self.right - e.right).max(self.left + e.left),
            bottom: (self.bottom - e.bottom).max(self.top + e.top),
        }
    }

    /// 与另一个矩形求交，用于裁剪超出父节点边界的子节点绘制区域。
    pub fn intersect(&self, other: &Rect) -> Rect {
        let r = Rect {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        if r.left >= r.right || r.top >= r.bottom {
            Rect::ZERO
        } else {
            r
        }
    }

    /// 求交并在交集非空时返回 `Some(Rect)`。
    pub fn intersect_non_empty(&self, other: &Rect) -> Option<Rect> {
        let r = self.intersect(other);
        (!r.is_empty()).then_some(r)
    }

    /// 沿主轴切出前 `amount` 像素，返回 (切出的, 剩下的)。
    /// 用于面板内部分行/分列（如编辑器分栏、AI 消息气泡），避免手算坐标出错。
    #[allow(dead_code)]
    pub fn split_top(&self, amount: f32) -> (Rect, Rect) {
        let cut = (self.top + amount).min(self.bottom);
        (
            Rect {
                bottom: cut,
                ..*self
            },
            Rect { top: cut, ..*self },
        )
    }

    #[allow(dead_code)]
    pub fn split_left(&self, amount: f32) -> (Rect, Rect) {
        let cut = (self.left + amount).min(self.right);
        (
            Rect {
                right: cut,
                ..*self
            },
            Rect { left: cut, ..*self },
        )
    }
}

/// 节点语义标识。`NodeId` 会随树重建而变化，命中测试返回语义化的 key 以便调用方直接 `match` 对应区域。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NodeKey {
    /// 纯容器，不参与命中。
    None,
    TitleBar,
    TitleBarThemeToggle,
    TitleBarBack,
    TitleBarAiToggle,
    TitleBarNotifications,
    TitleBarDesktop,
    TitleBarMarketplace,
    TitleBarTemplates,
    TitleBarAutomations,
    TitleBarNewWindow,
    Navigation,
    NavigationResize,
    Sidebar,
    SidebarResize,
    EditorColumn,
    TabBar,
    Editor,
    StatusBar,
    RightSidebar,
    RightSidebarResize,
    RightSidebarToolbar,
    RightSidebarBody,
}

/// 布局树节点键值契约：`is_inert` 为真的纯容器节点不参与 `hit` 命中返回。
pub trait LayoutKey: Copy + Eq {
    fn is_inert(self) -> bool {
        false
    }
}

impl LayoutKey for NodeKey {
    fn is_inert(self) -> bool {
        self == NodeKey::None
    }
}

impl<K: Copy + Eq> LayoutKey for Option<K> {
    fn is_inert(self) -> bool {
        self.is_none()
    }
}

struct Node<K> {
    style: Style,
    key: K,
    /// 隐藏节点不占空间、不参与命中测试，相当于条件渲染。
    /// 这和画成透明不同：透明节点仍会参与 flex 分配。
    hidden: bool,
    children: Vec<NodeId>,
    /// 布局解出来的绝对矩形。`layout()` 之前是 `ZERO`。
    rect: Rect,
    /// 与所有祖先裁剪区求交后的可见矩形。命中测试仅使用此字段，
    /// 确保滚出面板外不可见的行不会被命中。
    clip: Rect,
}

/// 泛型 Flex 控件树：默认 `K = NodeKey` 供主窗口外壳使用，任意业务面板可通过
/// `Tree::empty`（`Tree<Option<Hit>>`）或 `Tree::with_root` 复用同一套 Flex 排版与裁剪命中引擎。
pub struct Tree<K = NodeKey> {
    nodes: Vec<Node<K>>,
}

impl Tree<NodeKey> {
    /// 建树并插入主窗口外壳根节点。根的样式决定整棵树的主轴方向。
    pub fn new(root_style: Style) -> Self {
        Self::with_root(NodeKey::None, root_style)
    }
}

impl<K: Copy + Eq> Tree<Option<K>> {
    /// 为业务面板创建 `Tree<Option<K>>`，无需为纯布局容器定义空枚举变体。
    pub fn empty(root_style: Style) -> Self {
        Self::with_root(None, root_style)
    }

    /// 追加纯容器子节点（不参与点击命中）。
    pub fn add_box(&mut self, parent: NodeId, style: Style) -> NodeId {
        self.add(parent, None, style)
    }

    /// 追加可命中的业务控件子节点。
    pub fn add_hit(&mut self, parent: NodeId, key: K, style: Style) -> NodeId {
        self.add(parent, Some(key), style)
    }

    /// 命中测试并直接解包命中的业务键值 `K`。
    pub fn hit_key(&self, x: f32, y: f32) -> Option<K> {
        self.hit(x, y).and_then(|(_, key)| key)
    }
}

impl<K: LayoutKey> Tree<K> {
    /// 用指定根键值和样式建树。
    pub fn with_root(root_key: K, root_style: Style) -> Self {
        Tree {
            nodes: vec![Node {
                style: root_style,
                key: root_key,
                hidden: false,
                children: Vec::new(),
                rect: Rect::ZERO,
                clip: Rect::ZERO,
            }],
        }
    }

    /// 追加一个子节点，返回它的句柄。
    pub fn add(&mut self, parent: NodeId, key: K, style: Style) -> NodeId {
        let id = NodeId(self.nodes.len());
        self.nodes.push(Node {
            style,
            key,
            hidden: false,
            children: Vec::new(),
            rect: Rect::ZERO,
            clip: Rect::ZERO,
        });
        self.nodes[parent.0].children.push(id);
        id
    }

    /// 条件渲染。隐藏的子树整体不占空间。
    pub fn set_hidden(&mut self, id: NodeId, hidden: bool) {
        self.nodes[id.0].hidden = hidden;
    }

    pub fn is_hidden(&self, id: NodeId) -> bool {
        self.nodes[id.0].hidden
    }

    pub fn rect(&self, id: NodeId) -> Rect {
        self.nodes[id.0].rect
    }

    /// 与祖先裁剪区求交后的可见矩形。滚动面板画内容前要按它压裁剪。
    #[allow(dead_code)]
    pub fn clip(&self, id: NodeId) -> Rect {
        self.nodes[id.0].clip
    }

    #[allow(dead_code)]
    pub fn style_mut(&mut self, id: NodeId) -> &mut Style {
        &mut self.nodes[id.0].style
    }

    #[allow(dead_code)]
    pub fn key(&self, id: NodeId) -> K {
        self.nodes[id.0].key
    }

    #[allow(dead_code)]
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.nodes[id.0].children
    }

    /// 解算整棵树。`viewport` 是窗口客户区。
    pub fn layout(&mut self, viewport: Rect) {
        self.place(NodeId::ROOT, viewport, viewport);
    }

    /// 把 `id` 放进 `rect`，再排它的子节点。`clip` 是祖先累积下来的可见区。
    fn place(&mut self, id: NodeId, rect: Rect, clip: Rect) {
        let clip = rect.intersect(&clip);
        {
            let node = &mut self.nodes[id.0];
            node.rect = rect;
            node.clip = clip;
        }

        let padding = self.nodes[id.0].style.padding;
        let content = rect.inset(padding);

        // 只排可见子节点；隐藏的整棵子树塌成零矩形，免得残留上一帧的坐标
        // 被命中测试摸到（`clip` 为 ZERO 时 `contains` 恒假，但 rect 也一起清掉更干净）。
        let mut flow: Vec<NodeId> = Vec::new();
        let mut overlay: Vec<NodeId> = Vec::new();
        let mut hidden: Vec<NodeId> = Vec::new();
        for c in self.nodes[id.0].children.iter().copied() {
            let n = &self.nodes[c.0];
            if n.hidden {
                hidden.push(c);
            } else if n.style.is_overlay() {
                overlay.push(c);
            } else {
                flow.push(c);
            }
        }
        for h in hidden {
            self.collapse(h);
        }

        self.place_flow(id, content, clip, &flow);

        // 覆盖层压在同级 flow 节点上方，因此最后排版并最后绘制。
        //
        // 定位基准为父节点的 padding 盒（即 `rect`）以匹配 CSS `position: absolute` 语义：
        // 例如标题栏带有 `px-4` 时，相对内容盒（`content`）定位会导致 `right-[138px]` 的 AI 按钮多向左偏移 16px。
        for o in overlay {
            let r = self.overlay_rect(o, rect);
            self.place(o, r, clip);
        }
    }

    /// 覆盖层的绝对矩形：给了哪边就贴哪边，两边都给就拉伸，都不给就退回内容区原点。
    fn overlay_rect(&self, id: NodeId, content: Rect) -> Rect {
        let style = self.nodes[id.0].style;
        let Position::Overlay {
            left,
            top,
            right,
            bottom,
        } = style.position
        else {
            return content;
        };

        let axis_span =
            |lo: Option<f32>, hi: Option<f32>, size: Size, min: f32, start: f32, end: f32| {
                let extent = end - start;
                match (lo, hi) {
                    // 两边都锚定 → 拉伸，忽略 width/height
                    (Some(a), Some(b)) => (start + a, (end - b).max(start + a)),
                    (Some(a), None) => {
                        let s = start + a;
                        let len = match size {
                            Size::Fixed(v) => v.max(min),
                            Size::Grow(_) => (extent - a).max(min),
                        };
                        (s, s + len)
                    }
                    (None, Some(b)) => {
                        let e = end - b;
                        let len = match size {
                            Size::Fixed(v) => v.max(min),
                            Size::Grow(_) => (extent - b).max(min),
                        };
                        (e - len, e)
                    }
                    (None, None) => {
                        let len = match size {
                            Size::Fixed(v) => v.max(min),
                            Size::Grow(_) => extent,
                        };
                        (start, start + len)
                    }
                }
            };

        let (l, r) = axis_span(
            left,
            right,
            style.width,
            style.min_width,
            content.left,
            content.right,
        );
        let (t, b) = axis_span(
            top,
            bottom,
            style.height,
            style.min_height,
            content.top,
            content.bottom,
        );
        Rect {
            left: l,
            top: t,
            right: r,
            bottom: b,
        }
    }

    /// 沿主轴排列参与流的子节点。
    fn place_flow(&mut self, id: NodeId, content: Rect, clip: Rect, visible: &[NodeId]) {
        let (axis, gap) = {
            let s = &self.nodes[id.0].style;
            (s.axis, s.gap)
        };
        if visible.is_empty() {
            return;
        }

        let main_total = match axis {
            Axis::Row => content.width(),
            Axis::Column => content.height(),
        };
        let gaps = gap * (visible.len() - 1) as f32;

        // 主轴：固定的先扣掉，剩下的按权重分给 Grow，并守住各自的最小值。
        let sizes = solve_main_axis(
            visible
                .iter()
                .map(|c| {
                    let s = &self.nodes[c.0].style;
                    match axis {
                        Axis::Row => (s.width, s.min_width),
                        Axis::Column => (s.height, s.min_height),
                    }
                })
                .collect::<Vec<_>>()
                .as_slice(),
            (main_total - gaps).max(0.0),
        );

        let mut cursor = match axis {
            Axis::Row => content.left,
            Axis::Column => content.top,
        };
        for (child, main) in visible.iter().zip(sizes) {
            // 交叉轴一律拉伸到内容区；`Fixed` 则取固定值。
            let child_rect = match axis {
                Axis::Row => {
                    let h = match self.nodes[child.0].style.height {
                        Size::Fixed(v) => v.min(content.height()),
                        Size::Grow(_) => content.height(),
                    };
                    Rect::from_size(cursor, content.top, main, h)
                }
                Axis::Column => {
                    let w = match self.nodes[child.0].style.width {
                        Size::Fixed(v) => v.min(content.width()),
                        Size::Grow(_) => content.width(),
                    };
                    Rect::from_size(content.left, cursor, w, main)
                }
            };
            cursor += main + gap;
            self.place(*child, child_rect, clip);
        }
    }

    /// 把子树的矩形全部清零。
    fn collapse(&mut self, id: NodeId) {
        self.nodes[id.0].rect = Rect::ZERO;
        self.nodes[id.0].clip = Rect::ZERO;
        let children = self.nodes[id.0].children.clone();
        for c in children {
            self.collapse(c);
        }
    }

    /// 命中测试。返回最深、最靠上的那个带 key 的节点。
    ///
    /// 「最靠上」有两层：同为 flow 的兄弟里后画的盖在先画的上面，所以倒序找；
    /// 而覆盖层整体盖在 flow 兄弟之上，所以先查覆盖层：
    /// 拖动手柄需要压在相邻面板的边缘上才能拖到。
    pub fn hit(&self, x: f32, y: f32) -> Option<(NodeId, K)> {
        self.hit_in(NodeId::ROOT, x, y)
    }

    fn hit_in(&self, id: NodeId, x: f32, y: f32) -> Option<(NodeId, K)> {
        let node = &self.nodes[id.0];
        if node.hidden || !node.clip.contains(x, y) {
            return None;
        }
        let overlay_first = node
            .children
            .iter()
            .rev()
            .filter(|c| self.nodes[c.0].style.is_overlay())
            .chain(
                node.children
                    .iter()
                    .rev()
                    .filter(|c| !self.nodes[c.0].style.is_overlay()),
            );
        for child in overlay_first {
            if let Some(found) = self.hit_in(*child, x, y) {
                return Some(found);
            }
        }
        if node.key.is_inert() {
            None
        } else {
            Some((id, node.key))
        }
    }
}

/// 主轴分配：固定尺寸照付，剩余按权重分，最小值守住。
///
/// 分两遍是必要的：先按权重分一遍，把被最小值顶回去的项固定住再分剩下的，
/// 否则一个 `min_width: 340` 的 AI 面板会在窗口很窄时把编辑器挤成负数。
fn solve_main_axis(items: &[(Size, f32)], available: f32) -> Vec<f32> {
    let mut out: Vec<f32> = items
        .iter()
        .map(|(s, min)| s.fixed_part().max(*min))
        .collect();
    let mut settled: Vec<bool> = items
        .iter()
        .map(|(s, _)| matches!(s, Size::Fixed(_)))
        .collect();

    loop {
        let used: f32 = out
            .iter()
            .zip(&settled)
            .filter(|(_, s)| **s)
            .map(|(v, _)| *v)
            .sum();
        let remaining = (available - used).max(0.0);
        let total_weight: f32 = items
            .iter()
            .zip(&settled)
            .filter(|(_, s)| !**s)
            .map(|((s, _), _)| s.weight())
            .sum();

        if total_weight <= 0.0 {
            // 没有可伸缩的项了：剩下的未定项按各自最小值收尾。
            for i in 0..out.len() {
                if !settled[i] {
                    out[i] = items[i].1;
                    settled[i] = true;
                }
            }
            break;
        }

        // 分一遍，看有没有谁掉到最小值以下；有就把它钉住重来。
        let mut violated = None;
        for i in 0..items.len() {
            if settled[i] {
                continue;
            }
            let share = remaining * items[i].0.weight() / total_weight;
            if share < items[i].1 {
                violated = Some(i);
                break;
            }
            out[i] = share;
        }
        match violated {
            Some(i) => {
                out[i] = items[i].1;
                settled[i] = true;
            }
            None => break,
        }
    }
    out
}

/// 行列表的可视区计算。文件树、标签页、消息列表都要这套算术，
/// 每个面板各写一遍就意味着每个面板各错一次。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleRows {
    /// 首个应当绘制的行下标。
    pub start: usize,
    /// 末行的开区间上界。
    pub end: usize,
}

impl VisibleRows {
    pub fn range(&self) -> Range<usize> {
        self.start..self.end
    }
}

/// 定高行列表：给定总行数、行高、滚动偏移和可视高度，算出该画哪几行。
///
/// `scroll_top` 单位为行数，与 `shell.rs` 的滚动模型保持一致。
/// 多画一行是有意的：滚动到半行时底部那行露出一截，少画就会看到空白边。
pub fn visible_rows(
    total: usize,
    row_height: f32,
    scroll_top: usize,
    viewport: f32,
) -> VisibleRows {
    if total == 0 || row_height <= 0.0 || viewport <= 0.0 {
        return VisibleRows { start: 0, end: 0 };
    }
    let start = scroll_top.min(total);
    let count = (viewport / row_height).ceil() as usize + 1;
    VisibleRows {
        start,
        end: (start + count).min(total),
    }
}

/// 等高行命中；超出列表返回 None，不能夹到末行。带间距的文件树使用 sidebar 布局表。
#[allow(dead_code)]
pub fn row_at(y: f32, row_height: f32, scroll_top: usize, total: usize) -> Option<usize> {
    if y < 0.0 || row_height <= 0.0 {
        return None;
    }
    let index = scroll_top + (y / row_height) as usize;
    (index < total).then_some(index)
}

/// 物理像素 → DIP。
///
/// Direct2D 的 `GetSize()` 返回 DIP，而 Win32 鼠标消息（`WM_LBUTTONDOWN` 的 lParam）
/// 提供物理像素。两者在 100% 缩放下相等，高 DPI 下不换算会导致命中坐标系统性按缩放倍率偏移。
/// 布局全程在 DIP 空间进行，因此需要在输入入口完成换算。
pub fn to_dips(physical: f32, dpi: u32) -> f32 {
    if dpi == 0 {
        return physical; // 拿不到 DPI 时按 96 处理，总比除以零好
    }
    physical * 96.0 / dpi as f32
}

#[cfg(test)]
mod tests;

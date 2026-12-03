//! 与具体界面解耦的可序列化递归工作区分屏模型。
//!
//! Shell 标签页 ID 由应用层持有；同一标签页可同时出现在多个窗格中，
//! 每个窗格独立维护自身的标签顺序与当前激活项。

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;

pub const WORKSPACE_LAYOUT_VERSION: u32 = 1;
pub const MAX_PANES: usize = 32;
/// Maximum number of split edges between the root and a leaf.
pub const MAX_LAYOUT_DEPTH: usize = MAX_PANES - 1;
pub const DEFAULT_DIVIDER_THICKNESS: f32 = 1.0;
pub const DEFAULT_DIVIDER_HIT_SLOP: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PaneId(u64);

impl PaneId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(u64);

impl NodeId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    /// Children appear from left to right.
    Horizontal,
    /// Children appear from top to bottom.
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitDirection {
    Left,
    Right,
    Up,
    Down,
}

impl SplitDirection {
    const fn axis(self) -> Axis {
        match self {
            Self::Left | Self::Right => Axis::Horizontal,
            Self::Up | Self::Down => Axis::Vertical,
        }
    }

    const fn new_pane_first(self) -> bool {
        matches!(self, Self::Left | Self::Up)
    }
}

/// The pane's tab order is local to this view. The IDs refer to shell-owned
/// tabs, so the same ID may be present in another pane at the same time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pane {
    pub(crate) id: PaneId,
    #[serde(default)]
    pub(crate) tabs: Vec<u64>,
    #[serde(default)]
    pub(crate) active_tab: Option<u64>,
}

impl Pane {
    pub const fn id(&self) -> PaneId {
        self.id
    }

    pub fn tabs(&self) -> &[u64] {
        &self.tabs
    }

    pub const fn active_tab(&self) -> Option<u64> {
        self.active_tab
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Node {
    Leaf {
        pane: Pane,
    },
    Split {
        id: NodeId,
        axis: Axis,
        ratio: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
}

/// The persisted workspace layout. Fields stay private so callers make
/// changes through operations that preserve the tree invariants.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WorkspaceLayout {
    version: u32,
    root: Node,
    pub focused_pane: PaneId,
    next_pane_id: u64,
    next_node_id: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkspaceLayoutFields {
    version: u32,
    root: Node,
    focused_pane: PaneId,
    next_pane_id: u64,
    next_node_id: u64,
}

impl<'de> Deserialize<'de> for WorkspaceLayout {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        let fields = WorkspaceLayoutFields::deserialize(deserializer)?;
        let mut layout = Self {
            version: fields.version,
            root: fields.root,
            focused_pane: fields.focused_pane,
            next_pane_id: fields.next_pane_id,
            next_node_id: fields.next_node_id,
        };
        if !layout.contains_pane(layout.focused_pane) {
            if let Some(first) = layout.first_pane_id() {
                layout.focused_pane = first;
            }
        }
        layout.validate().map_err(D::Error::custom)?;
        Ok(layout)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayoutRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl LayoutRect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x <= self.x + self.width && y <= self.y + self.height
    }

    fn clipped_to(self, other: Self) -> Self {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = (self.x + self.width).min(other.x + other.width).max(left);
        let bottom = (self.y + self.height).min(other.y + other.height).max(top);
        Self::new(left, top, right - left, bottom - top)
    }

    fn expanded(self, amount: f32) -> Self {
        Self::new(
            self.x - amount,
            self.y - amount,
            self.width + amount * 2.0,
            self.height + amount * 2.0,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayoutSize {
    pub width: f32,
    pub height: f32,
}

impl LayoutSize {
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneGeometry {
    pub pane: PaneId,
    pub rect: LayoutRect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DividerGeometry {
    pub id: NodeId,
    pub axis: Axis,
    pub rect: LayoutRect,
    pub hit_rect: LayoutRect,
    pub parent_rect: LayoutRect,
    pub ratio: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutGeometry {
    pub panes: Vec<PaneGeometry>,
    pub dividers: Vec<DividerGeometry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitTarget {
    Pane(PaneId),
    Divider(NodeId),
}

impl LayoutGeometry {
    /// Dividers take precedence over pane rectangles, which makes their hit
    /// slop usable even when it overlaps the adjacent panes.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<HitTarget> {
        self.dividers
            .iter()
            .find(|divider| divider.hit_rect.contains(x, y))
            .map(|divider| HitTarget::Divider(divider.id))
            .or_else(|| {
                self.panes
                    .iter()
                    .find(|pane| pane.rect.contains(x, y))
                    .map(|pane| HitTarget::Pane(pane.pane))
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutError {
    PaneNotFound(PaneId),
    DividerNotFound(NodeId),
    TabNotFound { pane: PaneId, tab: u64 },
    DuplicateTab { pane: PaneId, tab: u64 },
    CannotRemoveLastPane,
    PaneLimitReached,
    MaximumDepthReached,
    IdExhausted,
    InvalidVersion(u32),
    InvalidRatio,
    InvalidGeometry,
    InvalidPaneId,
    InvalidNodeId,
    DuplicatePaneId(PaneId),
    DuplicateNodeId(NodeId),
    DuplicateTabs(PaneId),
    ActiveTabMissing(PaneId, u64),
    InvalidNextPaneId,
    InvalidNextNodeId,
    TooManyPanes,
    TooDeep,
    NoPanes,
}

impl fmt::Display for LayoutError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for LayoutError {}

impl WorkspaceLayout {
    pub fn new(initial_tab: Option<u64>) -> Self {
        let pane_id = PaneId(1);
        let mut tabs = Vec::new();
        if let Some(tab) = initial_tab {
            tabs.push(tab);
        }
        Self {
            version: WORKSPACE_LAYOUT_VERSION,
            root: Node::Leaf {
                pane: Pane {
                    id: pane_id,
                    tabs,
                    active_tab: initial_tab,
                },
            },
            focused_pane: pane_id,
            next_pane_id: 2,
            next_node_id: 1,
        }
    }

    pub const fn version(&self) -> u32 {
        self.version
    }

    pub const fn focused_pane(&self) -> PaneId {
        self.focused_pane
    }

    pub fn pane_ids(&self) -> Vec<PaneId> {
        let mut panes = Vec::new();
        collect_panes(&self.root, &mut panes);
        panes
    }

    pub fn pane(&self, id: PaneId) -> Option<&Pane> {
        find_pane(&self.root, id)
    }

    pub fn pane_mut(&mut self, id: PaneId) -> Option<&mut Pane> {
        find_pane_mut(&mut self.root, id)
    }

    pub fn panes(&self) -> Vec<&Pane> {
        let mut panes = Vec::new();
        collect_pane_refs(&self.root, &mut panes);
        panes
    }

    pub fn tab_ref_count(&self, tab: u64) -> usize {
        self.panes()
            .into_iter()
            .filter(|pane| pane.tabs.contains(&tab))
            .count()
    }

    pub fn validate(&self) -> Result<(), LayoutError> {
        if self.version != WORKSPACE_LAYOUT_VERSION {
            return Err(LayoutError::InvalidVersion(self.version));
        }

        let mut pane_ids = HashSet::new();
        let mut node_ids = HashSet::new();
        let mut max_pane_id = 0;
        let mut max_node_id = 0;
        let mut pane_count = 0;
        validate_node(
            &self.root,
            0,
            &mut pane_ids,
            &mut node_ids,
            &mut max_pane_id,
            &mut max_node_id,
            &mut pane_count,
        )?;
        if pane_count == 0 {
            return Err(LayoutError::NoPanes);
        }
        if pane_count > MAX_PANES {
            return Err(LayoutError::TooManyPanes);
        }
        if self.next_pane_id == 0 || self.next_pane_id <= max_pane_id {
            return Err(LayoutError::InvalidNextPaneId);
        }
        if self.next_node_id == 0 || self.next_node_id <= max_node_id {
            return Err(LayoutError::InvalidNextNodeId);
        }
        Ok(())
    }

    pub fn focus(&mut self, pane: PaneId) -> Result<(), LayoutError> {
        if !self.contains_pane(pane) {
            return Err(LayoutError::PaneNotFound(pane));
        }
        self.focused_pane = pane;
        Ok(())
    }

    pub fn split(
        &mut self,
        target: PaneId,
        direction: SplitDirection,
        initial_tab: Option<u64>,
    ) -> Result<PaneId, LayoutError> {
        let pane_count = self.pane_ids().len();
        if pane_count >= MAX_PANES {
            return Err(LayoutError::PaneLimitReached);
        }
        let depth = find_pane_depth(&self.root, target).ok_or(LayoutError::PaneNotFound(target))?;
        if depth + 1 > MAX_LAYOUT_DEPTH {
            return Err(LayoutError::MaximumDepthReached);
        }
        let new_pane_id = PaneId(self.allocate_pane_id()?);
        let split_id = NodeId(self.allocate_node_id()?);
        let new_pane = Node::Leaf {
            pane: Pane {
                id: new_pane_id,
                tabs: initial_tab.into_iter().collect(),
                active_tab: initial_tab,
            },
        };
        let replaced = replace_leaf_with_split(
            &mut self.root,
            target,
            split_id,
            direction.axis(),
            direction.new_pane_first(),
            new_pane,
        );
        debug_assert!(replaced);
        self.focused_pane = new_pane_id;
        Ok(new_pane_id)
    }

    /// Removes a pane and collapses its parent split, returning its tabs so
    /// the shell can move or close those views explicitly.
    pub fn remove_pane(&mut self, target: PaneId) -> Result<Pane, LayoutError> {
        if self.pane_ids().len() <= 1 {
            return Err(LayoutError::CannotRemoveLastPane);
        }
        if !self.contains_pane(target) {
            return Err(LayoutError::PaneNotFound(target));
        }
        let (root, removed) = remove_leaf(self.root.clone(), target);
        self.root = root.ok_or(LayoutError::NoPanes)?;
        let removed = removed.ok_or(LayoutError::PaneNotFound(target))?;
        if self.focused_pane == target {
            self.focused_pane = self.first_pane_id().ok_or(LayoutError::NoPanes)?;
        }
        Ok(removed)
    }

    pub fn add_tab(&mut self, pane: PaneId, tab: u64, select: bool) -> Result<(), LayoutError> {
        let pane = find_pane_mut(&mut self.root, pane).ok_or(LayoutError::PaneNotFound(pane))?;
        if pane.tabs.contains(&tab) {
            return Err(LayoutError::DuplicateTab { pane: pane.id, tab });
        }
        pane.tabs.push(tab);
        if select || pane.active_tab.is_none() {
            pane.active_tab = Some(tab);
        }
        Ok(())
    }

    pub fn select_tab(&mut self, pane: PaneId, tab: u64) -> Result<(), LayoutError> {
        let pane = find_pane_mut(&mut self.root, pane).ok_or(LayoutError::PaneNotFound(pane))?;
        if !pane.tabs.contains(&tab) {
            return Err(LayoutError::TabNotFound { pane: pane.id, tab });
        }
        pane.active_tab = Some(tab);
        Ok(())
    }

    pub fn remove_tab(&mut self, pane: PaneId, tab: u64) -> Result<(), LayoutError> {
        let pane = find_pane_mut(&mut self.root, pane).ok_or(LayoutError::PaneNotFound(pane))?;
        let index = pane
            .tabs
            .iter()
            .position(|candidate| *candidate == tab)
            .ok_or(LayoutError::TabNotFound { pane: pane.id, tab })?;
        pane.tabs.remove(index);
        if pane.active_tab == Some(tab) {
            pane.active_tab = pane
                .tabs
                .get(index.min(pane.tabs.len().saturating_sub(1)))
                .copied();
        }
        Ok(())
    }

    /// Moves a tab reference between panes or reorders it within one pane.
    /// The destination index is clamped to the end of the resulting tab list.
    pub fn move_tab(
        &mut self,
        tab: u64,
        from: PaneId,
        to: PaneId,
        destination_index: usize,
    ) -> Result<(), LayoutError> {
        if from == to {
            return self.reorder_tab(from, tab, destination_index);
        }
        if !self.contains_pane(from) {
            return Err(LayoutError::PaneNotFound(from));
        }
        if !self.contains_pane(to) {
            return Err(LayoutError::PaneNotFound(to));
        }
        if find_pane(&self.root, to)
            .expect("pane checked above")
            .tabs
            .contains(&tab)
        {
            return Err(LayoutError::DuplicateTab { pane: to, tab });
        }
        let source = find_pane_mut(&mut self.root, from).expect("pane checked above");
        let source_index = source
            .tabs
            .iter()
            .position(|candidate| *candidate == tab)
            .ok_or(LayoutError::TabNotFound { pane: from, tab })?;
        source.tabs.remove(source_index);
        if source.active_tab == Some(tab) {
            source.active_tab = source
                .tabs
                .get(source_index.min(source.tabs.len().saturating_sub(1)))
                .copied();
        }
        let destination = find_pane_mut(&mut self.root, to).expect("pane checked above");
        let index = destination_index.min(destination.tabs.len());
        destination.tabs.insert(index, tab);
        if destination.active_tab.is_none() {
            destination.active_tab = Some(tab);
        }
        Ok(())
    }

    pub fn reorder_tab(
        &mut self,
        pane: PaneId,
        tab: u64,
        destination_index: usize,
    ) -> Result<(), LayoutError> {
        let pane = find_pane_mut(&mut self.root, pane).ok_or(LayoutError::PaneNotFound(pane))?;
        let source_index = pane
            .tabs
            .iter()
            .position(|candidate| *candidate == tab)
            .ok_or(LayoutError::TabNotFound { pane: pane.id, tab })?;
        let item = pane.tabs.remove(source_index);
        let destination_index = destination_index.min(pane.tabs.len());
        pane.tabs.insert(destination_index, item);
        Ok(())
    }

    /// Removes references to tabs that no longer exist in the shell. Empty
    /// panes remain in the layout, and a removed active tab selects the first
    /// remaining tab in that pane.
    pub fn retain_tabs<I>(&mut self, valid_tabs: I)
    where
        I: IntoIterator<Item = u64>,
    {
        let valid_tabs: HashSet<u64> = valid_tabs.into_iter().collect();
        retain_tabs_in_node(&mut self.root, &valid_tabs);
    }

    /// Computes pane and divider rectangles in the supplied workspace bounds.
    /// When a region is too narrow to honor both child minimums, that split is
    /// laid out evenly so no invalid ratio or negative size reaches the view.
    pub fn geometry(
        &self,
        bounds: LayoutRect,
        min_pane_size: LayoutSize,
        divider_thickness: f32,
        hit_slop: f32,
    ) -> Result<LayoutGeometry, LayoutError> {
        validate_geometry_inputs(bounds, min_pane_size, divider_thickness, hit_slop)?;
        let mut geometry = LayoutGeometry::default();
        layout_node(
            &self.root,
            bounds,
            min_pane_size,
            divider_thickness,
            hit_slop,
            &mut geometry,
        );
        Ok(geometry)
    }

    /// Changes a divider ratio, clamped to the minimum space required by both
    /// child subtrees within the supplied parent rectangle.
    pub fn set_divider_ratio(
        &mut self,
        id: NodeId,
        ratio: f32,
        parent_rect: LayoutRect,
        min_pane_size: LayoutSize,
        divider_thickness: f32,
    ) -> Result<f32, LayoutError> {
        if !ratio.is_finite() {
            return Err(LayoutError::InvalidRatio);
        }
        validate_geometry_inputs(parent_rect, min_pane_size, divider_thickness, 0.0)?;
        let result = set_ratio_in_node(
            &mut self.root,
            id,
            ratio,
            parent_rect,
            min_pane_size,
            divider_thickness,
        )?;
        Ok(result)
    }

    /// Parses a persisted JSON snapshot and validates its structure. An
    /// unknown focused pane is repaired to the first pane; structural issues
    /// such as duplicate IDs or invalid ratios are rejected.
    pub fn from_snapshot(snapshot: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(snapshot)
    }

    fn contains_pane(&self, pane: PaneId) -> bool {
        find_pane(&self.root, pane).is_some()
    }

    fn first_pane_id(&self) -> Option<PaneId> {
        first_pane(&self.root)
    }

    fn allocate_pane_id(&mut self) -> Result<u64, LayoutError> {
        let id = self.next_pane_id;
        if id == 0 || id == u64::MAX {
            return Err(LayoutError::IdExhausted);
        }
        self.next_pane_id += 1;
        Ok(id)
    }

    fn allocate_node_id(&mut self) -> Result<u64, LayoutError> {
        let id = self.next_node_id;
        if id == 0 || id == u64::MAX {
            return Err(LayoutError::IdExhausted);
        }
        self.next_node_id += 1;
        Ok(id)
    }
}

fn validate_node(
    node: &Node,
    depth: usize,
    pane_ids: &mut HashSet<PaneId>,
    node_ids: &mut HashSet<NodeId>,
    max_pane_id: &mut u64,
    max_node_id: &mut u64,
    pane_count: &mut usize,
) -> Result<(), LayoutError> {
    if depth > MAX_LAYOUT_DEPTH {
        return Err(LayoutError::TooDeep);
    }
    match node {
        Node::Leaf { pane } => {
            if pane.id.0 == 0 {
                return Err(LayoutError::InvalidPaneId);
            }
            if !pane_ids.insert(pane.id) {
                return Err(LayoutError::DuplicatePaneId(pane.id));
            }
            *max_pane_id = (*max_pane_id).max(pane.id.0);
            *pane_count += 1;
            let mut tabs = HashSet::new();
            for tab in &pane.tabs {
                if !tabs.insert(*tab) {
                    return Err(LayoutError::DuplicateTabs(pane.id));
                }
            }
            if let Some(active) = pane.active_tab {
                if !tabs.contains(&active) {
                    return Err(LayoutError::ActiveTabMissing(pane.id, active));
                }
            }
            Ok(())
        }
        Node::Split {
            id,
            ratio,
            first,
            second,
            ..
        } => {
            if id.0 == 0 {
                return Err(LayoutError::InvalidNodeId);
            }
            if !node_ids.insert(*id) {
                return Err(LayoutError::DuplicateNodeId(*id));
            }
            *max_node_id = (*max_node_id).max(id.0);
            if !ratio.is_finite() || *ratio <= 0.0 || *ratio >= 1.0 {
                return Err(LayoutError::InvalidRatio);
            }
            validate_node(
                first,
                depth + 1,
                pane_ids,
                node_ids,
                max_pane_id,
                max_node_id,
                pane_count,
            )?;
            validate_node(
                second,
                depth + 1,
                pane_ids,
                node_ids,
                max_pane_id,
                max_node_id,
                pane_count,
            )
        }
    }
}

fn collect_panes(node: &Node, panes: &mut Vec<PaneId>) {
    match node {
        Node::Leaf { pane } => panes.push(pane.id),
        Node::Split { first, second, .. } => {
            collect_panes(first, panes);
            collect_panes(second, panes);
        }
    }
}

fn collect_pane_refs<'a>(node: &'a Node, panes: &mut Vec<&'a Pane>) {
    match node {
        Node::Leaf { pane } => panes.push(pane),
        Node::Split { first, second, .. } => {
            collect_pane_refs(first, panes);
            collect_pane_refs(second, panes);
        }
    }
}

fn find_pane(node: &Node, target: PaneId) -> Option<&Pane> {
    match node {
        Node::Leaf { pane } if pane.id == target => Some(pane),
        Node::Leaf { .. } => None,
        Node::Split { first, second, .. } => {
            find_pane(first, target).or_else(|| find_pane(second, target))
        }
    }
}

fn find_pane_mut(node: &mut Node, target: PaneId) -> Option<&mut Pane> {
    match node {
        Node::Leaf { pane } if pane.id == target => Some(pane),
        Node::Leaf { .. } => None,
        Node::Split { first, second, .. } => {
            if find_pane(first, target).is_some() {
                find_pane_mut(first, target)
            } else {
                find_pane_mut(second, target)
            }
        }
    }
}

fn first_pane(node: &Node) -> Option<PaneId> {
    match node {
        Node::Leaf { pane } => Some(pane.id),
        Node::Split { first, .. } => first_pane(first),
    }
}

fn find_pane_depth(node: &Node, target: PaneId) -> Option<usize> {
    fn walk(node: &Node, target: PaneId, depth: usize) -> Option<usize> {
        match node {
            Node::Leaf { pane } if pane.id == target => Some(depth),
            Node::Leaf { .. } => None,
            Node::Split { first, second, .. } => {
                walk(first, target, depth + 1).or_else(|| walk(second, target, depth + 1))
            }
        }
    }
    walk(node, target, 0)
}

fn replace_leaf_with_split(
    node: &mut Node,
    target: PaneId,
    id: NodeId,
    axis: Axis,
    new_first: bool,
    new_pane: Node,
) -> bool {
    match node {
        Node::Leaf { pane } if pane.id == target => {
            let old = std::mem::replace(node, new_pane.clone());
            let (first, second) = if new_first {
                (new_pane, old)
            } else {
                (old, new_pane)
            };
            *node = Node::Split {
                id,
                axis,
                ratio: 0.5,
                first: Box::new(first),
                second: Box::new(second),
            };
            true
        }
        Node::Leaf { .. } => false,
        Node::Split { first, second, .. } => {
            replace_leaf_with_split(first, target, id, axis, new_first, new_pane.clone())
                || replace_leaf_with_split(second, target, id, axis, new_first, new_pane)
        }
    }
}

fn remove_leaf(node: Node, target: PaneId) -> (Option<Node>, Option<Pane>) {
    match node {
        Node::Leaf { pane } if pane.id == target => (None, Some(pane)),
        Node::Leaf { pane } => (Some(Node::Leaf { pane }), None),
        Node::Split {
            first,
            second,
            id,
            axis,
            ratio,
        } => {
            let (first, removed) = remove_leaf(*first, target);
            if let Some(removed) = removed {
                let node = match first {
                    Some(first) => Node::Split {
                        id,
                        axis,
                        ratio,
                        first: Box::new(first),
                        second,
                    },
                    None => *second,
                };
                return (Some(node), Some(removed));
            }
            let first = Box::new(first.expect("unmatched subtree remains in the layout"));
            let (second, removed) = remove_leaf(*second, target);
            if let Some(removed) = removed {
                let node = match second {
                    Some(second) => Node::Split {
                        id,
                        axis,
                        ratio,
                        first,
                        second: Box::new(second),
                    },
                    None => *first,
                };
                return (Some(node), Some(removed));
            }
            (
                Some(Node::Split {
                    id,
                    axis,
                    ratio,
                    first,
                    second: Box::new(second.expect("unmatched subtree remains in the layout")),
                }),
                None,
            )
        }
    }
}

fn retain_tabs_in_node(node: &mut Node, valid_tabs: &HashSet<u64>) {
    match node {
        Node::Leaf { pane } => {
            pane.tabs.retain(|tab| valid_tabs.contains(tab));
            if pane.active_tab.is_some_and(|tab| !pane.tabs.contains(&tab)) {
                pane.active_tab = pane.tabs.first().copied();
            }
        }
        Node::Split { first, second, .. } => {
            retain_tabs_in_node(first, valid_tabs);
            retain_tabs_in_node(second, valid_tabs);
        }
    }
}

fn validate_geometry_inputs(
    bounds: LayoutRect,
    min_pane_size: LayoutSize,
    divider_thickness: f32,
    hit_slop: f32,
) -> Result<(), LayoutError> {
    if !bounds.x.is_finite()
        || !bounds.y.is_finite()
        || !bounds.width.is_finite()
        || !bounds.height.is_finite()
        || bounds.width < 0.0
        || bounds.height < 0.0
        || !min_pane_size.width.is_finite()
        || !min_pane_size.height.is_finite()
        || min_pane_size.width < 0.0
        || min_pane_size.height < 0.0
        || !divider_thickness.is_finite()
        || divider_thickness < 0.0
        || !hit_slop.is_finite()
        || hit_slop < 0.0
    {
        return Err(LayoutError::InvalidGeometry);
    }
    Ok(())
}

fn minimum_size(node: &Node, min_pane_size: LayoutSize, divider_thickness: f32) -> LayoutSize {
    match node {
        Node::Leaf { .. } => min_pane_size,
        Node::Split {
            axis,
            first,
            second,
            ..
        } => {
            let first = minimum_size(first, min_pane_size, divider_thickness);
            let second = minimum_size(second, min_pane_size, divider_thickness);
            match axis {
                Axis::Horizontal => LayoutSize::new(
                    first.width + divider_thickness + second.width,
                    first.height.max(second.height),
                ),
                Axis::Vertical => LayoutSize::new(
                    first.width.max(second.width),
                    first.height + divider_thickness + second.height,
                ),
            }
        }
    }
}

fn split_lengths(
    axis: Axis,
    ratio: f32,
    bounds: LayoutRect,
    first: &Node,
    second: &Node,
    min_pane_size: LayoutSize,
    divider_thickness: f32,
) -> (f32, f32, f32) {
    let axis_extent = match axis {
        Axis::Horizontal => bounds.width,
        Axis::Vertical => bounds.height,
    };
    let divider = divider_thickness.min(axis_extent);
    let available = (axis_extent - divider).max(0.0);
    let first_min = minimum_size(first, min_pane_size, divider_thickness);
    let second_min = minimum_size(second, min_pane_size, divider_thickness);
    let (first_min, second_min) = match axis {
        Axis::Horizontal => (first_min.width, second_min.width),
        Axis::Vertical => (first_min.height, second_min.height),
    };
    let requested = available * ratio;
    let first_extent = if available >= first_min + second_min {
        requested.clamp(first_min, available - second_min)
    } else {
        available * 0.5
    };
    (first_extent, available - first_extent, divider)
}

fn child_rects(
    axis: Axis,
    parent: LayoutRect,
    first_extent: f32,
    second_extent: f32,
    divider_extent: f32,
) -> (LayoutRect, LayoutRect, LayoutRect) {
    match axis {
        Axis::Horizontal => (
            LayoutRect::new(parent.x, parent.y, first_extent, parent.height),
            LayoutRect::new(
                parent.x + first_extent,
                parent.y,
                divider_extent,
                parent.height,
            ),
            LayoutRect::new(
                parent.x + first_extent + divider_extent,
                parent.y,
                second_extent,
                parent.height,
            ),
        ),
        Axis::Vertical => (
            LayoutRect::new(parent.x, parent.y, parent.width, first_extent),
            LayoutRect::new(
                parent.x,
                parent.y + first_extent,
                parent.width,
                divider_extent,
            ),
            LayoutRect::new(
                parent.x,
                parent.y + first_extent + divider_extent,
                parent.width,
                second_extent,
            ),
        ),
    }
}

fn layout_node(
    node: &Node,
    bounds: LayoutRect,
    min_pane_size: LayoutSize,
    divider_thickness: f32,
    hit_slop: f32,
    output: &mut LayoutGeometry,
) {
    match node {
        Node::Leaf { pane } => output.panes.push(PaneGeometry {
            pane: pane.id,
            rect: bounds,
        }),
        Node::Split {
            id,
            axis,
            ratio,
            first,
            second,
        } => {
            let (first_extent, second_extent, divider_extent) = split_lengths(
                *axis,
                *ratio,
                bounds,
                first,
                second,
                min_pane_size,
                divider_thickness,
            );
            let (first_rect, divider_rect, second_rect) =
                child_rects(*axis, bounds, first_extent, second_extent, divider_extent);
            output.dividers.push(DividerGeometry {
                id: *id,
                axis: *axis,
                rect: divider_rect,
                hit_rect: divider_rect.expanded(hit_slop).clipped_to(bounds),
                parent_rect: bounds,
                ratio: *ratio,
            });
            layout_node(
                first,
                first_rect,
                min_pane_size,
                divider_thickness,
                hit_slop,
                output,
            );
            layout_node(
                second,
                second_rect,
                min_pane_size,
                divider_thickness,
                hit_slop,
                output,
            );
        }
    }
}

fn set_ratio_in_node(
    node: &mut Node,
    target: NodeId,
    ratio: f32,
    parent_rect: LayoutRect,
    min_pane_size: LayoutSize,
    divider_thickness: f32,
) -> Result<f32, LayoutError> {
    match node {
        Node::Leaf { .. } => Err(LayoutError::DividerNotFound(target)),
        Node::Split {
            id,
            axis,
            ratio: current_ratio,
            first,
            second,
        } if *id == target => {
            let axis_extent = match axis {
                Axis::Horizontal => parent_rect.width,
                Axis::Vertical => parent_rect.height,
            };
            let divider = divider_thickness.min(axis_extent);
            let available = (axis_extent - divider).max(0.0);
            let first_min = minimum_size(first, min_pane_size, divider_thickness);
            let second_min = minimum_size(second, min_pane_size, divider_thickness);
            let (first_min, second_min) = match axis {
                Axis::Horizontal => (first_min.width, second_min.width),
                Axis::Vertical => (first_min.height, second_min.height),
            };
            let constrained_ratio = if available < first_min + second_min || available == 0.0 {
                0.5
            } else {
                ratio.clamp(first_min / available, 1.0 - second_min / available)
            };
            *current_ratio = constrained_ratio;
            Ok(constrained_ratio)
        }
        Node::Split { first, second, .. } => {
            // The caller supplies the target divider's parent rectangle from
            // geometry. Searching for its ID must not subdivide it again.
            match set_ratio_in_node(
                first,
                target,
                ratio,
                parent_rect,
                min_pane_size,
                divider_thickness,
            ) {
                Ok(result) => Ok(result),
                Err(LayoutError::DividerNotFound(_)) => set_ratio_in_node(
                    second,
                    target,
                    ratio,
                    parent_rect,
                    min_pane_size,
                    divider_thickness,
                ),
                Err(error) => Err(error),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(id: u64, tabs: &[u64], active_tab: Option<u64>) -> Node {
        Node::Leaf {
            pane: Pane {
                id: PaneId(id),
                tabs: tabs.to_vec(),
                active_tab,
            },
        }
    }

    fn nested_layout() -> WorkspaceLayout {
        WorkspaceLayout {
            version: WORKSPACE_LAYOUT_VERSION,
            root: Node::Split {
                id: NodeId(2),
                axis: Axis::Horizontal,
                ratio: 0.6,
                first: Box::new(Node::Split {
                    id: NodeId(1),
                    axis: Axis::Vertical,
                    ratio: 0.4,
                    first: Box::new(pane(1, &[10], Some(10))),
                    second: Box::new(pane(2, &[20], Some(20))),
                }),
                second: Box::new(pane(3, &[30], Some(30))),
            },
            focused_pane: PaneId(3),
            next_pane_id: 4,
            next_node_id: 3,
        }
    }

    #[test]
    fn nested_geometry_and_hit_testing_follow_split_axes() {
        let layout = nested_layout();
        let geometry = layout
            .geometry(
                LayoutRect::new(0.0, 0.0, 1000.0, 600.0),
                LayoutSize::new(100.0, 80.0),
                4.0,
                8.0,
            )
            .unwrap();

        assert_eq!(geometry.panes.len(), 3);
        assert_eq!(geometry.dividers.len(), 2);
        assert_eq!(geometry.panes[0].pane, PaneId(1));
        assert!((geometry.panes[0].rect.width - 597.6).abs() < 0.01);
        assert!((geometry.panes[1].rect.y - 242.4).abs() < 0.01);
        assert!((geometry.panes[2].rect.x - 601.6).abs() < 0.01);
        assert_eq!(
            geometry.hit_test(601.0, 300.0),
            Some(HitTarget::Divider(NodeId(2)))
        );
        assert_eq!(
            geometry.hit_test(100.0, 100.0),
            Some(HitTarget::Pane(PaneId(1)))
        );
    }

    #[test]
    fn nested_divider_uses_its_own_parent_bounds_without_subdividing_again() {
        let mut layout = WorkspaceLayout::new(Some(1));
        let right = layout
            .split(layout.focused_pane, SplitDirection::Right, Some(2))
            .unwrap();
        layout.split(right, SplitDirection::Right, Some(3)).unwrap();
        let bounds = LayoutRect::new(40.0, 60.0, 1200.0, 700.0);
        let minimum = LayoutSize::new(180.0, 120.0);
        let geometry = layout.geometry(bounds, minimum, 6.0, 5.0).unwrap();
        let nested = geometry.dividers[1];
        assert!((nested.parent_rect.width - 597.0).abs() < 0.01);
        let applied = layout
            .set_divider_ratio(nested.id, 0.65, nested.parent_rect, minimum, 6.0)
            .unwrap();
        assert!((applied - 0.65).abs() < 0.001);
        let updated = layout.geometry(bounds, minimum, 6.0, 5.0).unwrap();
        let middle = updated
            .panes
            .iter()
            .find(|pane| pane.pane == right)
            .unwrap();
        assert!((middle.rect.width - 591.0 * 0.65).abs() < 0.01);
        assert_eq!(updated.panes[0], geometry.panes[0]);
    }

    #[test]
    fn split_and_close_collapse_parent_and_return_tab_references() {
        let mut layout = WorkspaceLayout::new(Some(11));
        let original = layout.pane_ids()[0];
        let second = layout
            .split(original, SplitDirection::Right, Some(22))
            .unwrap();
        let third = layout.split(original, SplitDirection::Down, None).unwrap();
        assert_eq!(layout.pane_ids(), vec![original, third, second]);
        assert!(layout.remove_pane(third).unwrap().tabs().is_empty());
        assert_eq!(layout.pane_ids(), vec![original, second]);
        assert_eq!(layout.focused_pane(), original);
        assert_eq!(layout.remove_pane(second).unwrap().tabs(), &[22]);
        assert_eq!(layout.pane_ids(), vec![original]);
        assert!(matches!(
            layout.remove_pane(original),
            Err(LayoutError::CannotRemoveLastPane)
        ));
        layout.validate().unwrap();
    }

    #[test]
    fn tab_moves_keep_empty_panes_and_preserve_shared_tab_references() {
        let mut layout = WorkspaceLayout::new(Some(7));
        let first = layout.pane_ids()[0];
        let second = layout.split(first, SplitDirection::Right, Some(7)).unwrap();
        assert_eq!(layout.tab_ref_count(7), 2);
        layout.add_tab(first, 8, true).unwrap();
        layout.move_tab(8, first, second, 0).unwrap();
        assert_eq!(layout.pane(first).unwrap().tabs(), &[7]);
        assert_eq!(layout.pane(second).unwrap().tabs(), &[8, 7]);
        assert!(matches!(
            layout.move_tab(7, first, second, 0),
            Err(LayoutError::DuplicateTab { .. })
        ));
        layout.remove_tab(first, 7).unwrap();
        assert!(layout.pane(first).unwrap().tabs().is_empty());
        assert_eq!(layout.pane(first).unwrap().active_tab(), None);
        assert_eq!(layout.pane(second).unwrap().tabs(), &[8, 7]);
    }

    #[test]
    fn serde_roundtrip_and_invalid_snapshot_handling_are_bounded() {
        let layout = nested_layout();
        let json = serde_json::to_string(&layout).unwrap();
        let loaded = WorkspaceLayout::from_snapshot(&json).unwrap();
        assert_eq!(loaded, layout);

        let mut duplicate_pane_value: serde_json::Value = serde_json::from_str(&json).unwrap();
        duplicate_pane_value["root"]["first"]["second"]["pane"]["id"] = 1.into();
        let duplicate_pane = serde_json::to_string(&duplicate_pane_value).unwrap();
        assert!(WorkspaceLayout::from_snapshot(&duplicate_pane).is_err());

        let invalid_focus = json.replace("\"focused_pane\":3", "\"focused_pane\":999");
        let repaired = WorkspaceLayout::from_snapshot(&invalid_focus).unwrap();
        assert_eq!(repaired.focused_pane(), PaneId(1));

        let invalid_ratio = json.replace("\"ratio\":0.6", "\"ratio\":NaN");
        assert!(WorkspaceLayout::from_snapshot(&invalid_ratio).is_err());

        let mut deep_root = pane(1, &[], None);
        for depth in 0..=MAX_LAYOUT_DEPTH {
            deep_root = Node::Split {
                id: NodeId(depth as u64 + 1),
                axis: Axis::Horizontal,
                ratio: 0.5,
                first: Box::new(deep_root),
                second: Box::new(pane(depth as u64 + 2, &[], None)),
            };
        }
        let too_deep = WorkspaceLayout {
            version: WORKSPACE_LAYOUT_VERSION,
            root: deep_root,
            focused_pane: PaneId(1),
            next_pane_id: (MAX_LAYOUT_DEPTH + 3) as u64,
            next_node_id: (MAX_LAYOUT_DEPTH + 2) as u64,
        };
        let too_deep = serde_json::to_string(&too_deep).unwrap();
        assert!(WorkspaceLayout::from_snapshot(&too_deep).is_err());
    }

    #[test]
    fn narrow_window_splits_evenly_and_ratio_drag_obeys_minimums() {
        let mut layout = WorkspaceLayout::new(None);
        let first = layout.pane_ids()[0];
        layout.split(first, SplitDirection::Right, None).unwrap();
        let geometry = layout
            .geometry(
                LayoutRect::new(0.0, 0.0, 100.0, 200.0),
                LayoutSize::new(80.0, 80.0),
                DEFAULT_DIVIDER_THICKNESS,
                DEFAULT_DIVIDER_HIT_SLOP,
            )
            .unwrap();
        assert_eq!(geometry.panes[0].rect.width, 49.5);
        assert_eq!(geometry.panes[1].rect.width, 49.5);
        let divider = geometry.dividers[0];
        let adjusted = layout
            .set_divider_ratio(
                divider.id,
                0.1,
                divider.parent_rect,
                LayoutSize::new(20.0, 20.0),
                DEFAULT_DIVIDER_THICKNESS,
            )
            .unwrap();
        assert!(adjusted >= 20.0 / 99.0);
        assert!(adjusted <= 1.0 - 20.0 / 99.0);
    }

    #[test]
    fn retained_shell_tabs_remove_stale_references_without_removing_panes() {
        let mut layout = nested_layout();
        layout.retain_tabs([10, 30]);
        assert_eq!(layout.pane(PaneId(1)).unwrap().tabs(), &[10]);
        assert!(layout.pane(PaneId(2)).unwrap().tabs().is_empty());
        assert_eq!(layout.pane(PaneId(2)).unwrap().active_tab(), None);
        assert_eq!(layout.pane_ids().len(), 3);
    }
}

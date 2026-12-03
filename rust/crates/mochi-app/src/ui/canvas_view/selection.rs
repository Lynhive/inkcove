//! 多选、橡皮筋框选（Marquee）、四角缩放、批量移动/对齐/删除。
use super::*;
use std::collections::HashSet;

impl State {
    pub fn is_selected(&self, element: Element) -> bool {
        self.selection.contains(&element) || self.selected == Some(element)
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
        self.selected = None;
    }

    pub fn set_single_selection(&mut self, element: Option<Element>) {
        self.selection.clear();
        if let Some(elem) = element {
            self.selection.push(elem);
        }
        self.selected = element;
    }

    pub fn set_selection(&mut self, items: Vec<Element>) {
        let mut unique = Vec::with_capacity(items.len());
        for item in items {
            if !unique.contains(&item) {
                unique.push(item);
            }
        }
        self.selected = unique.last().copied();
        self.selection = unique;
    }

    pub fn toggle_selection(&mut self, element: Element) -> bool {
        if let Some(pos) = self.selection.iter().position(|e| *e == element) {
            self.selection.remove(pos);
            self.selected = self.selection.last().copied();
            false
        } else {
            self.selection.push(element);
            self.selected = Some(element);
            true
        }
    }

    pub fn select_all(&mut self) -> bool {
        self.finish_editing();
        let mut all = Vec::new();
        for i in 0..self.document.frames.len() {
            all.push(Element::Frame(i));
        }
        for i in 0..self.document.cards.len() {
            all.push(Element::Card(i));
        }
        for i in 0..self.document.texts.len() {
            all.push(Element::Text(i));
        }
        for i in 0..self.document.strokes.len() {
            all.push(Element::Stroke(i));
        }
        for i in 0..self.document.connectors.len() {
            all.push(Element::Connector(i));
        }
        let changed = self.selection != all;
        self.set_selection(all);
        self.sync_selected_style();
        changed
    }

    /// 收集当前选中的 Frame 内包含但未被直接选中的子元素，避免多选时重复位移。
    pub(super) fn collect_frame_children(&self) -> Vec<Element> {
        self.collect_children_for_frames(
            &self
                .selection
                .iter()
                .filter_map(|e| match e {
                    Element::Frame(i) => Some(*i),
                    _ => None,
                })
                .collect::<Vec<_>>(),
        )
    }

    pub(super) fn collect_children_for_frames(&self, frame_indices: &[usize]) -> Vec<Element> {
        if frame_indices.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut push_unique = |elem: Element| {
            if !self.is_selected(elem) && !out.contains(&elem) {
                out.push(elem);
            }
        };
        for &fi in frame_indices {
            let Some(frame) = self.document.frames.get(fi) else {
                continue;
            };
            let fb = frame.bounds();
            for (i, other) in self.document.frames.iter().enumerate() {
                if i != fi && fb.contains_bounds(other.bounds()) {
                    push_unique(Element::Frame(i));
                }
            }
            for i in 0..self.document.cards.len() {
                if let Some(b) = self.bounds(Element::Card(i)) {
                    if fb.contains(b.center(), 0.0) {
                        push_unique(Element::Card(i));
                    }
                }
            }
            for (i, t) in self.document.texts.iter().enumerate() {
                if fb.contains(t.bounds().center(), 0.0) {
                    push_unique(Element::Text(i));
                }
            }
            for (i, s) in self.document.strokes.iter().enumerate() {
                if let Some(b) = s.bounds() {
                    if fb.contains(b.center(), 0.0) {
                        push_unique(Element::Stroke(i));
                    }
                }
            }
        }
        out
    }

    pub(super) fn translate_element(&mut self, element: Element, dx: f64, dy: f64) {
        match element {
            Element::Frame(i) => {
                if let Some(f) = self.document.frames.get_mut(i) {
                    f.x += dx;
                    f.y += dy;
                }
            }
            Element::Card(i) => {
                if let Some(c) = self.document.cards.get_mut(i) {
                    c.x += dx;
                    c.y += dy;
                }
            }
            Element::Text(i) => {
                if let Some(t) = self.document.texts.get_mut(i) {
                    t.x += dx;
                    t.y += dy;
                }
            }
            Element::Stroke(i) => {
                if let Some(s) = self.document.strokes.get_mut(i) {
                    for p in &mut s.points {
                        p.x += dx;
                        p.y += dy;
                    }
                }
            }
            Element::Connector(i) => {
                if let Some(conn) = self.document.connectors.get_mut(i) {
                    if let mochi_core::canvas::ConnectorEnd::Free { x, y } = &mut conn.from {
                        *x += dx;
                        *y += dy;
                    }
                    if let mochi_core::canvas::ConnectorEnd::Free { x, y } = &mut conn.to {
                        *x += dx;
                        *y += dy;
                    }
                }
            }
        }
    }

    pub(super) fn move_selected_by(&mut self, dx: f64, dy: f64, frame_children: &[Element]) {
        let items = if self.selection.is_empty() {
            self.selected.into_iter().collect::<Vec<_>>()
        } else {
            self.selection.clone()
        };
        for elem in items {
            self.translate_element(elem, dx, dy);
        }
        for &child in frame_children {
            self.translate_element(child, dx, dy);
        }
    }

    pub(super) fn marquee_elements(&self, start: Point, current: Point) -> Vec<Element> {
        let rect = Bounds::from_points(start, current);
        let mut hits = Vec::new();
        for (i, frame) in self.document.frames.iter().enumerate() {
            let fb = frame.bounds();
            let started_in_body = fb.contains(start, -2.0) && start.y > fb.top + 32.0;
            if rect.intersects(fb) && (!started_in_body || !fb.contains_bounds(rect)) {
                hits.push(Element::Frame(i));
            }
        }
        for i in 0..self.document.cards.len() {
            if self
                .bounds(Element::Card(i))
                .is_some_and(|b| rect.intersects(b))
            {
                hits.push(Element::Card(i));
            }
        }
        for (i, text) in self.document.texts.iter().enumerate() {
            if rect.intersects(text.bounds()) {
                hits.push(Element::Text(i));
            }
        }
        for (i, stroke) in self.document.strokes.iter().enumerate() {
            if stroke.bounds().is_some_and(|b| rect.intersects(b)) {
                hits.push(Element::Stroke(i));
            }
        }
        for (i, conn) in self.document.connectors.iter().enumerate() {
            if self
                .document
                .connector_bounds(conn)
                .is_some_and(|b| rect.intersects(b))
            {
                hits.push(Element::Connector(i));
            }
        }
        hits
    }

    pub fn can_align(&self) -> bool {
        self.selection
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Element::Frame(_) | Element::Card(_) | Element::Text(_) | Element::Stroke(_)
                )
            })
            .count()
            >= 2
    }

    pub fn align_selected(&mut self, mode: AlignMode) -> bool {
        self.finish_editing();
        let targets: Vec<(Element, Bounds)> = self
            .selection
            .iter()
            .copied()
            .filter(|e| {
                matches!(
                    e,
                    Element::Frame(_) | Element::Card(_) | Element::Text(_) | Element::Stroke(_)
                )
            })
            .filter_map(|e| self.bounds(e).map(|b| (e, b)))
            .collect();
        if targets.len() < 2 {
            return false;
        }
        let Some(union) = targets.iter().map(|(_, b)| *b).reduce(Bounds::union) else {
            return false;
        };
        let mut selected_frames: Vec<(usize, f64)> = targets
            .iter()
            .filter_map(|(e, b)| match e {
                Element::Frame(fi) => Some((*fi, (b.right - b.left) * (b.bottom - b.top))),
                _ => None,
            })
            .collect();
        selected_frames.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        let mut assigned_children = HashSet::new();
        let frame_children: Vec<(usize, Vec<Element>)> = selected_frames
            .into_iter()
            .map(|(fi, _)| {
                let children = self
                    .collect_children_for_frames(&[fi])
                    .into_iter()
                    .filter(|child| assigned_children.insert(*child))
                    .collect();
                (fi, children)
            })
            .collect();
        self.begin_change();
        for (elem, b) in targets {
            let (dx, dy) = match mode {
                AlignMode::Left => (union.left - b.left, 0.0),
                AlignMode::CenterH => (
                    (union.left + union.right) / 2.0 - (b.left + b.right) / 2.0,
                    0.0,
                ),
                AlignMode::Right => (union.right - b.right, 0.0),
                AlignMode::Top => (0.0, union.top - b.top),
                AlignMode::CenterV => (
                    0.0,
                    (union.top + union.bottom) / 2.0 - (b.top + b.bottom) / 2.0,
                ),
                AlignMode::Bottom => (0.0, union.bottom - b.bottom),
            };
            if dx.abs() > f64::EPSILON || dy.abs() > f64::EPSILON {
                self.translate_element(elem, dx, dy);
                if let Element::Frame(fi) = elem {
                    if let Some((_, children)) = frame_children.iter().find(|(id, _)| *id == fi) {
                        for &child in children {
                            self.translate_element(child, dx, dy);
                        }
                    }
                }
            }
        }
        self.finish_change();
        true
    }

    pub fn delete_selected(&mut self) {
        self.finish_editing();
        let items: Vec<Element> = if !self.selection.is_empty() {
            self.selection.clone()
        } else if let Some(single) = self.selected {
            vec![single]
        } else {
            return;
        };
        let mut frames = Vec::new();
        let mut cards = Vec::new();
        let mut texts = Vec::new();
        let mut strokes = Vec::new();
        let mut connectors = Vec::new();
        for item in items {
            match item {
                Element::Frame(i) => frames.push(i),
                Element::Card(i) => cards.push(i),
                Element::Text(i) => texts.push(i),
                Element::Stroke(i) => strokes.push(i),
                Element::Connector(i) => connectors.push(i),
            }
        }
        let remove_sorted = |indices: &mut Vec<usize>, len: usize| -> Vec<usize> {
            indices.retain(|&i| i < len);
            indices.sort_unstable();
            indices.dedup();
            indices.reverse();
            indices.clone()
        };
        let connectors = remove_sorted(&mut connectors, self.document.connectors.len());
        let strokes = remove_sorted(&mut strokes, self.document.strokes.len());
        let texts = remove_sorted(&mut texts, self.document.texts.len());
        let cards = remove_sorted(&mut cards, self.document.cards.len());
        let frames = remove_sorted(&mut frames, self.document.frames.len());
        if connectors.is_empty()
            && strokes.is_empty()
            && texts.is_empty()
            && cards.is_empty()
            && frames.is_empty()
        {
            self.clear_selection();
            return;
        }
        self.begin_change();
        let mut deleted_ids = HashSet::new();
        for i in connectors {
            self.document.connectors.remove(i);
        }
        for i in strokes {
            self.document.strokes.remove(i);
        }
        for i in texts {
            deleted_ids.insert(self.document.texts.remove(i).id);
        }
        for i in cards {
            deleted_ids.insert(self.document.cards.remove(i).id);
        }
        for i in frames {
            deleted_ids.insert(self.document.frames.remove(i).id);
        }
        if !deleted_ids.is_empty() {
            self.document.prune_broken_connectors();
        }
        self.clear_selection();
        self.finish_change();
    }

    pub fn resize_corner_at(
        &self,
        body: Rect,
        x: f32,
        y: f32,
    ) -> Option<(Element, ResizeCorner, Point)> {
        if self.editor.is_some() || self.tool != Tool::Select {
            return None;
        }
        let elem = match self.selection.as_slice() {
            [only] => *only,
            [] => self.selected?,
            _ => return None,
        };
        if !matches!(elem, Element::Card(_) | Element::Frame(_)) {
            return None;
        }
        let bounds = self.bounds(elem)?;
        let rect = self.screen_rect(body, bounds);
        let corners = [
            (
                ResizeCorner::TopLeft,
                (rect.left, rect.top),
                Point {
                    x: bounds.right,
                    y: bounds.bottom,
                },
            ),
            (
                ResizeCorner::TopRight,
                (rect.right, rect.top),
                Point {
                    x: bounds.left,
                    y: bounds.bottom,
                },
            ),
            (
                ResizeCorner::BottomLeft,
                (rect.left, rect.bottom),
                Point {
                    x: bounds.right,
                    y: bounds.top,
                },
            ),
            (
                ResizeCorner::BottomRight,
                (rect.right, rect.bottom),
                Point {
                    x: bounds.left,
                    y: bounds.top,
                },
            ),
        ];
        for (corner, (cx, cy), anchor) in corners {
            let hit_rect = Rect::from_size(cx - 7.0, cy - 7.0, 14.0, 14.0);
            if hit_rect.contains(x, y) {
                return Some((elem, corner, anchor));
            }
        }
        None
    }

    pub(super) fn apply_corner_resize(
        &mut self,
        element: Element,
        corner: ResizeCorner,
        anchor: Point,
        point: Point,
    ) {
        let (min_w, max_w, min_h, max_h) = match element {
            Element::Card(_) => (140.0, 2000.0, 84.0, 2000.0),
            Element::Frame(_) => (160.0, 10_000.0, 100.0, 10_000.0),
            _ => return,
        };
        let (left, right) = match corner {
            ResizeCorner::TopLeft | ResizeCorner::BottomLeft => {
                let width = (anchor.x - point.x).clamp(min_w, max_w);
                (anchor.x - width, anchor.x)
            }
            ResizeCorner::TopRight | ResizeCorner::BottomRight => {
                let width = (point.x - anchor.x).clamp(min_w, max_w);
                (anchor.x, anchor.x + width)
            }
        };
        let (top, bottom) = match corner {
            ResizeCorner::TopLeft | ResizeCorner::TopRight => {
                let height = (anchor.y - point.y).clamp(min_h, max_h);
                (anchor.y - height, anchor.y)
            }
            ResizeCorner::BottomLeft | ResizeCorner::BottomRight => {
                let height = (point.y - anchor.y).clamp(min_h, max_h);
                (anchor.y, anchor.y + height)
            }
        };
        match element {
            Element::Card(i) => {
                if let Some(card) = self.document.cards.get_mut(i) {
                    card.x = left;
                    card.y = top;
                    card.width = right - left;
                    card.height = bottom - top;
                }
            }
            Element::Frame(i) => {
                if let Some(frame) = self.document.frames.get_mut(i) {
                    frame.x = left;
                    frame.y = top;
                    frame.width = right - left;
                    frame.height = bottom - top;
                }
            }
            _ => {}
        }
    }
}

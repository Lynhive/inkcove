//! 四边连接锚点（Ports）、一拉即连、关系词与分区框原位编辑。
use super::*;
use mochi_core::canvas::{AnchorSide, Connector, ConnectorEnd, Frame};

#[derive(Debug, Clone, PartialEq)]
pub struct PortDot {
    pub id: String,
    pub side: AnchorSide,
    pub world: Point,
    pub screen: (f32, f32),
    pub hot: bool,
}

impl State {
    pub fn screen_point(&self, body: Rect, p: Point) -> (f32, f32) {
        let v = &self.document.viewport;
        (
            body.left + ((p.x - v.x) * v.zoom) as f32,
            body.top + ((p.y - v.y) * v.zoom) as f32,
        )
    }

    pub fn pointer_hover(&mut self, body: Rect, x: f32, y: f32) -> bool {
        let next = body.contains(x, y).then_some((x, y));
        if self.hover_pointer == next {
            return false;
        }
        let prev_ports = self.visible_ports(body);
        self.hover_pointer = next;
        let next_ports = self.visible_ports(body);
        prev_ports != next_ports
    }

    pub fn pointer_leave(&mut self) -> bool {
        self.hover_pointer.take().is_some()
    }

    fn connectable_objects(&self) -> Vec<(Element, &str, Bounds)> {
        let mut list = Vec::new();
        for (i, card) in self.document.cards.iter().enumerate().rev() {
            if let Some(b) = self.bounds(Element::Card(i)) {
                list.push((Element::Card(i), card.id.as_str(), b));
            }
        }
        for (i, text) in self.document.texts.iter().enumerate().rev() {
            list.push((Element::Text(i), text.id.as_str(), text.bounds()));
        }
        for (i, frame) in self.document.frames.iter().enumerate().rev() {
            list.push((Element::Frame(i), frame.id.as_str(), frame.bounds()));
        }
        list
    }

    /// 计算当前应展示四边连接锚点的对象（悬停卡片/选中卡片/连线吸附目标）。
    pub fn visible_ports(&self, body: Rect) -> Vec<PortDot> {
        if self.editor.is_some() {
            return Vec::new();
        }
        let connecting = matches!(
            self.gesture,
            Some(Gesture::Connect { .. } | Gesture::ReconnectEnd { .. })
        );
        if !connecting && !matches!(self.tool, Tool::Select | Tool::Connector) {
            return Vec::new();
        }

        let mut target_ids: Vec<String> = Vec::new();
        let mut push_id = |id: &str| {
            if !target_ids.iter().any(|existing| existing == id) {
                target_ids.push(id.to_owned());
            }
        };

        if self.selection.len() <= 1 {
            match self.selected {
                Some(Element::Card(i)) => {
                    if let Some(c) = self.document.cards.get(i) {
                        push_id(&c.id);
                    }
                }
                Some(Element::Text(i)) if self.tool == Tool::Connector => {
                    if let Some(t) = self.document.texts.get(i) {
                        push_id(&t.id);
                    }
                }
                Some(Element::Frame(i)) if self.tool == Tool::Connector => {
                    if let Some(f) = self.document.frames.get(i) {
                        push_id(&f.id);
                    }
                }
                _ => {}
            }
        }

        if let Some((hx, hy)) = self.hover_pointer {
            for (elem, id, b) in self.connectable_objects() {
                if matches!(elem, Element::Frame(_)) && self.tool != Tool::Connector && !connecting
                {
                    continue;
                }
                if matches!(elem, Element::Text(_)) && self.tool != Tool::Connector && !connecting {
                    continue;
                }
                let r = self.screen_rect(body, b);
                let expanded =
                    Rect::new(r.left - 18.0, r.top - 18.0, r.right + 18.0, r.bottom + 18.0);
                if expanded.contains(hx, hy) {
                    push_id(id);
                    if !connecting {
                        break;
                    }
                }
            }
        }

        let snap = match &self.gesture {
            Some(Gesture::Connect { snap_target, .. }) => snap_target.as_ref(),
            Some(Gesture::ReconnectEnd { snap_target, .. }) => snap_target.as_ref(),
            _ => None,
        };
        if let Some((id, _, _)) = snap {
            push_id(id);
        }

        let mut dots = Vec::new();
        for id in target_ids {
            let Some(bounds) = self.document.object_bounds_by_id(&id) else {
                continue;
            };
            for side in AnchorSide::ALL {
                let world = side.anchor_on(bounds);
                let screen = self.screen_point(body, world);
                let hovered = self
                    .hover_pointer
                    .is_some_and(|(hx, hy)| (hx - screen.0).hypot(hy - screen.1) <= 10.0);
                let snapped = snap.is_some_and(|(sid, sside, _)| sid == &id && *sside == side);
                dots.push(PortDot {
                    id: id.clone(),
                    side,
                    world,
                    screen,
                    hot: hovered || snapped,
                });
            }
        }
        dots
    }

    pub fn port_at(&self, body: Rect, x: f32, y: f32) -> Option<(String, AnchorSide, Point)> {
        if self.editor.is_some() || !matches!(self.tool, Tool::Select | Tool::Connector) {
            return None;
        }
        let mut best: Option<(f32, String, AnchorSide, Point)> = None;
        for (elem, id, bounds) in self.connectable_objects() {
            if matches!(elem, Element::Frame(_) | Element::Text(_)) && self.tool != Tool::Connector
            {
                continue;
            }
            for side in AnchorSide::ALL {
                let world = side.anchor_on(bounds);
                let (sx, sy) = self.screen_point(body, world);
                let dist = (x - sx).hypot(y - sy);
                if dist <= 10.5 && best.as_ref().is_none_or(|b| dist < b.0) {
                    best = Some((dist, id.to_owned(), side, world));
                }
            }
        }
        best.map(|(_, id, side, world)| (id, side, world))
    }

    pub(super) fn snap_connect_target(
        &self,
        body: Rect,
        x: f32,
        y: f32,
        exclude_id: Option<&str>,
    ) -> Option<(String, AnchorSide, Point)> {
        let mut best_port: Option<(f32, String, AnchorSide, Point)> = None;
        for (_, id, bounds) in self.connectable_objects() {
            if exclude_id == Some(id) {
                continue;
            }
            for side in AnchorSide::ALL {
                let world = side.anchor_on(bounds);
                let (sx, sy) = self.screen_point(body, world);
                let dist = (x - sx).hypot(y - sy);
                if dist <= 20.0 && best_port.as_ref().is_none_or(|b| dist < b.0) {
                    best_port = Some((dist, id.to_owned(), side, world));
                }
            }
        }
        if let Some((_, id, side, world)) = best_port {
            return Some((id, side, world));
        }

        let point = self.world(body, x, y);
        for (elem, id, bounds) in self.connectable_objects() {
            if exclude_id == Some(id) {
                continue;
            }
            let inside = match elem {
                Element::Frame(_) => self.frame_border_or_header_hit(bounds, point),
                _ => bounds.contains(point, 0.0),
            };
            if inside {
                let side = AnchorSide::ALL
                    .into_iter()
                    .min_by(|a, b| {
                        let pa = a.anchor_on(bounds);
                        let pb = b.anchor_on(bounds);
                        let da = (pa.x - point.x).hypot(pa.y - point.y);
                        let db = (pb.x - point.x).hypot(pb.y - point.y);
                        da.total_cmp(&db)
                    })
                    .unwrap_or(AnchorSide::Left);
                return Some((id.to_owned(), side, side.anchor_on(bounds)));
            }
        }
        None
    }

    pub(super) fn frame_border_or_header_hit(&self, b: Bounds, point: Point) -> bool {
        let tol = 8.0 / self.document.viewport.zoom;
        if !b.contains(point, tol) {
            return false;
        }
        let header_h = 34.0;
        let in_header = point.y >= b.top - tol && point.y <= (b.top + header_h).min(b.bottom);
        let on_border = (point.x - b.left).abs() <= tol
            || (point.x - b.right).abs() <= tol
            || (point.y - b.top).abs() <= tol
            || (point.y - b.bottom).abs() <= tol;
        in_header || on_border
    }

    /// 选中单条连线时，命中其起点或终点圆柄以支持重新拖拽挂载。
    pub fn connector_endpoint_at(&self, body: Rect, x: f32, y: f32) -> Option<(usize, bool)> {
        if self.editor.is_some() || self.tool != Tool::Select || self.selection.len() > 1 {
            return None;
        }
        let Some(Element::Connector(index)) = self.selected else {
            return None;
        };
        let conn = self.document.connectors.get(index)?;
        let (from_pt, _) = self.document.resolve_endpoint(&conn.from)?;
        let (to_pt, _) = self.document.resolve_endpoint(&conn.to)?;
        let (tx, ty) = self.screen_point(body, to_pt);
        if (x - tx).hypot(y - ty) <= 9.5 {
            return Some((index, true));
        }
        let (fx, fy) = self.screen_point(body, from_pt);
        if (x - fx).hypot(y - fy) <= 9.5 {
            return Some((index, false));
        }
        None
    }

    pub fn connector_label_pill_rect(&self, body: Rect, index: usize) -> Option<Rect> {
        let conn = self.document.connectors.get(index)?;
        let mid = self.document.connector_midpoint(conn)?;
        let (mx, my) = self.screen_point(body, mid);
        let editing = self
            .editor
            .as_ref()
            .filter(|e| e.kind == EditKind::ConnectorLabel(index));
        let sample = if let Some(ed) = editing {
            let (shown, _) = ed.field.buffer.display_text();
            if shown.is_empty() {
                mochi_i18n::text("surfaces.canvas.relation_placeholder").to_owned()
            } else {
                shown.into_owned()
            }
        } else if !conn.label.is_empty() {
            conn.label.clone()
        } else if self.is_selected(Element::Connector(index)) {
            mochi_i18n::text("surfaces.canvas.relation_add_hint").to_owned()
        } else {
            return None;
        };
        let measured = super::super::text::measure(&sample, TextStyle::Small);
        let width = (measured + 24.0).clamp(if editing.is_some() { 96.0 } else { 52.0 }, 280.0);
        let height = if editing.is_some() { 28.0 } else { 24.0 };
        Some(Rect::from_size(
            mx - width / 2.0,
            my - height / 2.0,
            width,
            height,
        ))
    }

    pub fn frame_title_edit_rect(&self, body: Rect, index: usize) -> Option<Rect> {
        let frame = self.document.frames.get(index)?;
        let r = self.screen_rect(body, frame.bounds());
        let width = (r.width() - 20.0).clamp(96.0, 260.0);
        Some(Rect::from_size(r.left + 10.0, r.top + 6.0, width, 26.0))
    }

    pub fn edit_connector_label(&mut self, index: usize) {
        if self
            .editor
            .as_ref()
            .is_some_and(|e| e.kind == EditKind::ConnectorLabel(index))
        {
            return;
        }
        self.finish_editing();
        let Some(initial) = self.document.connectors.get(index).map(|c| c.label.clone()) else {
            return;
        };
        self.begin_change();
        let mut field =
            TextField::localized("surfaces.canvas.relation_placeholder").with_text(&initial);
        field.style = TextStyle::Small;
        field.select_all();
        self.editor = Some(TextEditor {
            kind: EditKind::ConnectorLabel(index),
            index,
            field,
        });
        self.set_single_selection(Some(Element::Connector(index)));
        self.sync_selected_style();
    }

    pub fn edit_frame_title(&mut self, index: usize) {
        if self
            .editor
            .as_ref()
            .is_some_and(|e| e.kind == EditKind::FrameTitle(index))
        {
            return;
        }
        self.finish_editing();
        let Some(initial) = self.document.frames.get(index).map(|f| f.title.clone()) else {
            return;
        };
        self.begin_change();
        let mut field =
            TextField::localized("surfaces.canvas.frame_placeholder").with_text(&initial);
        field.style = TextStyle::Label;
        field.select_all();
        self.editor = Some(TextEditor {
            kind: EditKind::FrameTitle(index),
            index,
            field,
        });
        self.set_single_selection(Some(Element::Frame(index)));
        self.sync_selected_style();
    }

    pub(super) fn finalize_connect(
        &mut self,
        from: ConnectorEnd,
        start_world: Point,
        current: Point,
        snap_target: Option<(String, AnchorSide, Point)>,
    ) {
        let to = if let Some((id, side, _)) = snap_target {
            if let ConnectorEnd::Attached { id: from_id, .. } = &from {
                if from_id == &id {
                    return;
                }
            }
            ConnectorEnd::Attached { id, side }
        } else {
            let moved = (current.x - start_world.x).hypot(current.y - start_world.y)
                * self.document.viewport.zoom;
            if moved < 10.0 {
                return;
            }
            ConnectorEnd::Free {
                x: current.x,
                y: current.y,
            }
        };
        let id = self.document.next_id("conn");
        let index = self.document.connectors.len();
        self.document.connectors.push(Connector {
            id,
            from,
            to,
            label: String::new(),
            color: COLORS[self.color],
            width: 2.0,
        });
        self.set_single_selection(Some(Element::Connector(index)));
        if self.tool == Tool::Connector {
            self.tool = Tool::Select;
        }
    }

    pub(super) fn finalize_create_frame(&mut self, start: Point, current: Point) {
        let dragged =
            (current.x - start.x).hypot(current.y - start.y) * self.document.viewport.zoom;
        let (x, y, width, height) = if dragged < 12.0 {
            (start.x, start.y, 480.0, 320.0)
        } else {
            let b = Bounds::from_points(start, current);
            (
                b.left,
                b.top,
                (b.right - b.left).clamp(160.0, 10_000.0),
                (b.bottom - b.top).clamp(100.0, 10_000.0),
            )
        };
        let number = self.document.frames.len() + 1;
        let title = format!(
            "{} {number}",
            mochi_i18n::text("surfaces.canvas.frame_default")
        );
        let id = self.document.next_id("frame");
        let index = self.document.frames.len();
        self.document.frames.push(Frame {
            id,
            title,
            x,
            y,
            width,
            height,
            color: COLORS[self.color],
        });
        self.tool = Tool::Select;
        self.set_single_selection(Some(Element::Frame(index)));
        self.finish_change();
        self.edit_frame_title(index);
    }
}

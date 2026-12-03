//! 处理画布元素选择、橡皮筋框选、连线/分区框手势、AI 编辑、变更记录和撤销重做。
use super::super::{editor, widgets::FieldKey};
use super::*;

impl State {
    pub fn ai_edit_ready(&self) -> bool {
        self.editor.is_none() && self.gesture.is_none() && self.checkpoint.is_none()
    }

    /// 把一整个工具批次作为一个撤销步骤应用。App 会先持久化一份克隆。
    pub fn apply_ai_edit(
        &mut self,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        if !self.ai_edit_ready() {
            return Err(mochi_i18n::text("surfaces.canvas.busy").into());
        }
        let (mut next, mut result) =
            mochi_core::ai::tools::canvas_tools::edit(&self.document, name, args)?;
        for text in &mut next.texts {
            if !self
                .document
                .texts
                .iter()
                .any(|before| before.id == text.id)
            {
                update_height(text);
            }
        }
        next.validate().map_err(|e| e.to_string())?;
        result["revision"] = serde_json::json!(mochi_core::canvas::drawing::revision(&next));
        self.begin_change();
        self.document = next;
        self.clear_selection();
        self.finish_change();
        Ok(result)
    }

    pub(super) fn begin_change(&mut self) {
        if self.checkpoint.is_none() {
            self.checkpoint = Some(self.document.clone());
        }
    }

    pub(super) fn finish_change(&mut self) {
        let Some(mut before) = self.checkpoint.take() else {
            return;
        };
        before.viewport = self.document.viewport.clone();
        if before != self.document {
            if self.undo.len() == 32 {
                self.undo.remove(0);
            }
            self.undo.push(before);
            self.redo.clear();
        }
    }

    pub fn undo_redo(&mut self, redo: bool) -> bool {
        self.finish_editing();
        self.release();
        let source = if redo { &mut self.redo } else { &mut self.undo };
        let Some(mut previous) = source.pop() else {
            return false;
        };
        previous.viewport = self.document.viewport.clone();
        let current = std::mem::replace(&mut self.document, previous);
        if redo {
            self.undo.push(current);
        } else {
            self.redo.push(current);
        }
        self.clear_selection();
        true
    }

    pub fn element_at(&self, point: Point) -> Option<Element> {
        let zoom = self.document.viewport.zoom;
        self.document
            .texts
            .iter()
            .rposition(|t| t.bounds().contains(point, 0.0))
            .map(Element::Text)
            .or_else(|| {
                self.document
                    .strokes
                    .iter()
                    .rposition(|s| s.hit(point, 6.0 / zoom))
                    .map(Element::Stroke)
            })
            .or_else(|| {
                self.document
                    .connectors
                    .iter()
                    .rposition(|c| self.document.connector_hit(c, point, 7.0 / zoom))
                    .map(Element::Connector)
            })
            .or_else(|| {
                self.document
                    .cards
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(i, _)| self.bounds(Element::Card(*i)).unwrap().contains(point, 0.0))
                    .map(|(i, _)| Element::Card(i))
            })
            .or_else(|| {
                self.document
                    .frames
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, f)| self.frame_border_or_header_hit(f.bounds(), point))
                    .map(|(i, _)| Element::Frame(i))
            })
    }

    pub fn set_tool(&mut self, tool: Tool) {
        self.finish_editing();
        self.release();
        self.tool = tool;
        self.clear_selection();
    }

    pub fn pointer_down(&mut self, body: Rect, x: f32, y: f32, pan: bool) {
        self.pointer_down_with_modifiers(body, x, y, pan, false);
    }

    pub fn pointer_down_with_modifiers(
        &mut self,
        body: Rect,
        x: f32,
        y: f32,
        pan: bool,
        shift: bool,
    ) {
        if body.contains(x, y) {
            self.hover_pointer = Some((x, y));
        }
        let point = self.world(body, x, y);
        if pan || self.tool == Tool::Hand {
            self.finish_editing();
            self.gesture = Some(Gesture::Pan {
                pointer: (x, y),
                viewport: (self.document.viewport.x, self.document.viewport.y),
            });
            return;
        }
        if let Some(kind) = self.editor.as_ref().map(|e| e.kind) {
            let inside = match kind {
                EditKind::Text(index) => self
                    .document
                    .texts
                    .get(index)
                    .is_some_and(|t| t.bounds().contains(point, 0.0)),
                EditKind::ConnectorLabel(index) => self
                    .connector_label_pill_rect(body, index)
                    .is_some_and(|r| r.contains(x, y)),
                EditKind::FrameTitle(index) => self
                    .frame_title_edit_rect(body, index)
                    .is_some_and(|r| r.contains(x, y)),
            };
            if inside {
                self.text_click(body, x, y, shift);
                self.gesture = Some(Gesture::TextSelect);
                return;
            }
        }
        self.finish_editing();

        match self.tool {
            Tool::Pen => {
                self.clear_selection();
                self.begin_change();
                self.draft = Some(Stroke {
                    id: self.document.next_id("stroke"),
                    points: vec![point],
                    color: COLORS[self.color],
                    width: WIDTHS[self.width],
                });
                self.gesture = Some(Gesture::Draw);
            }
            Tool::Eraser => {
                self.clear_selection();
                self.begin_change();
                self.erase_at(point);
                self.gesture = Some(Gesture::Erase(point));
            }
            Tool::Text => {
                self.clear_selection();
                if let Some(Element::Text(index)) = self.element_at(point) {
                    self.edit_text(index);
                } else {
                    self.create_text(point);
                }
            }
            Tool::Frame => {
                self.clear_selection();
                self.begin_change();
                self.gesture = Some(Gesture::CreateFrame {
                    start: point,
                    current: point,
                });
            }
            Tool::Connector => {
                self.clear_selection();
                self.begin_change();
                if let Some((id, side, anchor_pt)) = self
                    .port_at(body, x, y)
                    .or_else(|| self.snap_connect_target(body, x, y, None))
                {
                    self.gesture = Some(Gesture::Connect {
                        from: ConnectorEnd::Attached { id, side },
                        start_world: anchor_pt,
                        current: anchor_pt,
                        snap_target: None,
                    });
                } else {
                    self.gesture = Some(Gesture::Connect {
                        from: ConnectorEnd::Free {
                            x: point.x,
                            y: point.y,
                        },
                        start_world: point,
                        current: point,
                        snap_target: None,
                    });
                }
            }
            Tool::Select => {
                if let Some((element, corner, anchor)) = self.resize_corner_at(body, x, y) {
                    self.begin_change();
                    self.gesture = Some(Gesture::ResizeCorner {
                        element,
                        corner,
                        anchor,
                    });
                    return;
                }
                if let Some((index, is_to)) = self.connector_endpoint_at(body, x, y) {
                    self.begin_change();
                    self.gesture = Some(Gesture::ReconnectEnd {
                        index,
                        is_to,
                        current: point,
                        snap_target: None,
                    });
                    return;
                }
                if let Some((id, side, anchor_pt)) = self.port_at(body, x, y) {
                    self.begin_change();
                    self.gesture = Some(Gesture::Connect {
                        from: ConnectorEnd::Attached { id, side },
                        start_world: anchor_pt,
                        current: anchor_pt,
                        snap_target: None,
                    });
                    return;
                }
                if let Some(elem) = self.element_at(point) {
                    if !shift
                        && self.selection.len() == 1
                        && matches!(elem, Element::Connector(_))
                        && self.selected == Some(elem)
                    {
                        if let Element::Connector(ci) = elem {
                            if self.document.connectors[ci].label.is_empty()
                                && self
                                    .connector_label_pill_rect(body, ci)
                                    .is_some_and(|r| r.contains(x, y))
                            {
                                self.edit_connector_label(ci);
                                return;
                            }
                        }
                    }
                    if shift {
                        let kept = self.toggle_selection(elem);
                        self.sync_selected_style();
                        if kept {
                            let frame_children = self.collect_frame_children();
                            self.begin_change();
                            self.gesture = Some(Gesture::Move {
                                previous: point,
                                frame_children,
                            });
                        }
                    } else {
                        if self.is_selected(elem) {
                            self.selected = Some(elem);
                        } else {
                            self.set_single_selection(Some(elem));
                        }
                        self.sync_selected_style();
                        let frame_children = self.collect_frame_children();
                        self.begin_change();
                        self.gesture = Some(Gesture::Move {
                            previous: point,
                            frame_children,
                        });
                    }
                } else {
                    // 空白处拖动：标准橡皮筋矩形框选（Space+拖动 或 Hand 工具负责平移）
                    let base = if shift {
                        self.selection.clone()
                    } else {
                        self.clear_selection();
                        Vec::new()
                    };
                    self.gesture = Some(Gesture::Marquee {
                        start: point,
                        current: point,
                        base,
                    });
                }
            }
            Tool::Hand => {}
        }
    }

    pub fn pointer_move(&mut self, body: Rect, x: f32, y: f32) -> bool {
        if body.contains(x, y) {
            self.hover_pointer = Some((x, y));
        }
        let Some(gesture) = self.gesture.clone() else {
            return false;
        };
        let point = self.world(body, x, y);
        match gesture {
            Gesture::Pan { pointer, viewport } => {
                self.document.viewport.x =
                    viewport.0 - f64::from(x - pointer.0) / self.document.viewport.zoom;
                self.document.viewport.y =
                    viewport.1 - f64::from(y - pointer.1) / self.document.viewport.zoom;
            }
            Gesture::Draw => {
                if !body.contains(x, y) {
                    return false;
                }
                if let Some(stroke) = &mut self.draft {
                    if stroke.points.len() < 100_000
                        && stroke.points.last().is_none_or(|last| {
                            (last.x - point.x).hypot(last.y - point.y) * self.document.viewport.zoom
                                >= 0.6
                        })
                    {
                        stroke.points.push(point);
                    }
                }
            }
            Gesture::Erase(previous) => {
                if !body.contains(x, y) {
                    return false;
                }
                let distance = (point.x - previous.x).hypot(point.y - previous.y);
                let steps = (distance * self.document.viewport.zoom / 4.0)
                    .ceil()
                    .clamp(1.0, 2000.0) as usize;
                for step in 1..=steps {
                    let t = step as f64 / steps as f64;
                    self.erase_at(Point {
                        x: previous.x + (point.x - previous.x) * t,
                        y: previous.y + (point.y - previous.y) * t,
                    });
                }
                self.gesture = Some(Gesture::Erase(point));
            }
            Gesture::Move {
                previous,
                frame_children,
            } => {
                let (dx, dy) = (point.x - previous.x, point.y - previous.y);
                self.move_selected_by(dx, dy, &frame_children);
                self.gesture = Some(Gesture::Move {
                    previous: point,
                    frame_children,
                });
            }
            Gesture::Marquee { start, base, .. } => {
                let mut next = base.clone();
                if (point.x - start.x).hypot(point.y - start.y) * self.document.viewport.zoom >= 2.0
                {
                    for elem in self.marquee_elements(start, point) {
                        if !next.contains(&elem) {
                            next.push(elem);
                        }
                    }
                }
                self.set_selection(next);
                self.sync_selected_style();
                self.gesture = Some(Gesture::Marquee {
                    start,
                    current: point,
                    base,
                });
            }
            Gesture::Resize => {
                if let Some(Element::Text(i)) = self.selected {
                    let text = &mut self.document.texts[i];
                    text.width = (point.x - text.x).clamp(80.0, 4000.0);
                    update_height(text);
                }
            }
            Gesture::ResizeCorner {
                element,
                corner,
                anchor,
            } => {
                self.apply_corner_resize(element, corner, anchor, point);
            }
            Gesture::Connect {
                from, start_world, ..
            } => {
                let exclude = match &from {
                    ConnectorEnd::Attached { id, .. } => Some(id.as_str()),
                    ConnectorEnd::Free { .. } => None,
                };
                let snap_target = self.snap_connect_target(body, x, y, exclude);
                let current = snap_target.as_ref().map(|(_, _, p)| *p).unwrap_or(point);
                self.gesture = Some(Gesture::Connect {
                    from,
                    start_world,
                    current,
                    snap_target,
                });
            }
            Gesture::ReconnectEnd { index, is_to, .. } => {
                let exclude = self.document.connectors.get(index).and_then(|c| {
                    let other = if is_to { &c.from } else { &c.to };
                    match other {
                        ConnectorEnd::Attached { id, .. } => Some(id.clone()),
                        ConnectorEnd::Free { .. } => None,
                    }
                });
                let snap_target = self.snap_connect_target(body, x, y, exclude.as_deref());
                let new_end = match &snap_target {
                    Some((id, side, _)) => ConnectorEnd::Attached {
                        id: id.clone(),
                        side: *side,
                    },
                    None => ConnectorEnd::Free {
                        x: point.x,
                        y: point.y,
                    },
                };
                if let Some(conn) = self.document.connectors.get_mut(index) {
                    if is_to {
                        conn.to = new_end;
                    } else {
                        conn.from = new_end;
                    }
                }
                self.gesture = Some(Gesture::ReconnectEnd {
                    index,
                    is_to,
                    current: point,
                    snap_target,
                });
            }
            Gesture::CreateFrame { start, .. } => {
                self.gesture = Some(Gesture::CreateFrame {
                    start,
                    current: point,
                });
            }
            Gesture::TextSelect => self.text_click(body, x, y, true),
        }
        true
    }

    pub fn release(&mut self) {
        let finished = self.gesture.take();
        if let Some(stroke) = self.draft.take() {
            self.document.strokes.push(stroke);
        }
        match finished {
            Some(Gesture::Connect {
                from,
                start_world,
                current,
                snap_target,
            }) => {
                self.finalize_connect(from, start_world, current, snap_target);
            }
            Some(Gesture::CreateFrame { start, current }) => {
                self.finalize_create_frame(start, current);
                return;
            }
            _ => {}
        }
        if self.editor.is_none() {
            self.finish_change();
        }
    }

    pub fn cancel_gesture(&mut self) {
        self.draft = None;
        self.gesture = None;
        if let Some(mut before) = self.checkpoint.take() {
            before.viewport = self.document.viewport.clone();
            self.document = before;
        }
    }

    fn erase_at(&mut self, point: Point) {
        let tolerance = 8.0 / self.document.viewport.zoom;
        self.document.strokes.retain(|s| !s.hit(point, tolerance));
    }

    pub fn begin_resize(&mut self) {
        self.finish_editing();
        self.begin_change();
        self.gesture = Some(Gesture::Resize);
    }

    pub fn create_text(&mut self, point: Point) {
        self.finish_editing();
        self.begin_change();
        let index = self.document.texts.len();
        self.document.texts.push(TextNote {
            id: self.document.next_id("text"),
            x: point.x,
            y: point.y,
            width: 320.0,
            height: 64.0,
            text: String::new(),
            color: COLORS[self.color],
            font_size: FONT_SIZES[self.font_size],
        });
        self.editor = Some(TextEditor {
            kind: EditKind::Text(index),
            index,
            field: TextField::localized("surfaces.canvas.placeholder"),
        });
        self.set_single_selection(Some(Element::Text(index)));
    }

    pub fn edit_text(&mut self, index: usize) {
        if self
            .editor
            .as_ref()
            .is_some_and(|e| e.kind == EditKind::Text(index))
        {
            return;
        }
        self.finish_editing();
        self.begin_change();
        let Some(text) = self.document.texts.get(index) else {
            return;
        };
        self.editor = Some(TextEditor {
            kind: EditKind::Text(index),
            index,
            field: TextField::localized("surfaces.canvas.placeholder").with_text(&text.text),
        });
        self.set_single_selection(Some(Element::Text(index)));
        self.sync_selected_style();
    }

    pub fn sync_text(&mut self) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        match editor.kind {
            EditKind::Text(index) => {
                if let Some(text) = self.document.texts.get_mut(index) {
                    text.text = editor.field.text().to_owned();
                    update_height(text);
                }
            }
            EditKind::ConnectorLabel(index) => {
                if editor.field.text().contains('\n') {
                    let sanitized = editor.field.text().replace('\n', " ");
                    editor.field.set_text(&sanitized);
                }
                if let Some(conn) = self.document.connectors.get_mut(index) {
                    conn.label = editor.field.text().trim().to_owned();
                }
            }
            EditKind::FrameTitle(index) => {
                if editor.field.text().contains('\n') {
                    let sanitized = editor.field.text().replace('\n', " ");
                    editor.field.set_text(&sanitized);
                }
                if let Some(frame) = self.document.frames.get_mut(index) {
                    frame.title = editor.field.text().trim().to_owned();
                }
            }
        }
    }

    pub fn finish_editing(&mut self) {
        self.sync_text();
        if let Some(edit) = self.editor.take() {
            match edit.kind {
                EditKind::Text(index) => {
                    if self
                        .document
                        .texts
                        .get(index)
                        .is_some_and(|t| t.text.trim().is_empty())
                    {
                        self.document.texts.remove(index);
                        self.document.prune_broken_connectors();
                        self.clear_selection();
                    }
                }
                EditKind::ConnectorLabel(_) => {}
                EditKind::FrameTitle(index) => {
                    if let Some(frame) = self.document.frames.get_mut(index) {
                        if frame.title.trim().is_empty() {
                            frame.title = format!(
                                "{} {}",
                                mochi_i18n::text("surfaces.canvas.frame_default"),
                                index + 1
                            );
                        }
                    }
                }
            }
            self.finish_change();
        }
    }

    pub fn text_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        let Some(kind) = self.editor.as_ref().map(|e| e.kind) else {
            return false;
        };
        if matches!(kind, EditKind::ConnectorLabel(_) | EditKind::FrameTitle(_)) {
            if key == 0x1b || key == 0x0d {
                self.finish_editing();
                return true;
            }
            let e = self.editor.as_mut().unwrap();
            if ctrl && matches!(key, 0x5a | 0x59) {
                if key == 0x59 || shift {
                    e.field.buffer.redo();
                } else {
                    e.field.buffer.undo();
                }
            } else {
                match e.field.key(key, shift, ctrl) {
                    FieldKey::Edited => {}
                    FieldKey::Submit | FieldKey::Cancel => {
                        self.finish_editing();
                        return true;
                    }
                    FieldKey::Ignored => return false,
                }
            }
            self.sync_text();
            return true;
        }

        if key == 0x1b || (ctrl && key == 0x0d) {
            self.finish_editing();
            return true;
        }
        let EditKind::Text(text_index) = kind else {
            return false;
        };
        let rect = logical_text_rect(&self.document.texts[text_index]);
        let Some(e) = &mut self.editor else {
            return false;
        };
        if ctrl && matches!(key, 0x5a | 0x59) {
            if key == 0x59 || shift {
                e.field.buffer.redo();
            } else {
                e.field.buffer.undo();
            }
        } else if key == 0x0d {
            e.field.buffer.insert("\n");
        } else if e.field.multiline_key(rect, key, shift, ctrl) == FieldKey::Ignored {
            return false;
        }
        self.sync_text();
        true
    }

    pub fn text_click(&mut self, body: Rect, x: f32, y: f32, extend: bool) {
        let Some(kind) = self.editor.as_ref().map(|e| e.kind) else {
            return;
        };
        match kind {
            EditKind::ConnectorLabel(index) => {
                if let Some(pill) = self.connector_label_pill_rect(body, index) {
                    if let Some(e) = &mut self.editor {
                        e.field.click((x - pill.left - 10.0).max(0.0), extend);
                    }
                }
            }
            EditKind::FrameTitle(index) => {
                if let Some(rect) = self.frame_title_edit_rect(body, index) {
                    if let Some(e) = &mut self.editor {
                        e.field.click((x - rect.left - 8.0).max(0.0), extend);
                    }
                }
            }
            EditKind::Text(index) => {
                let point = self.world(body, x, y);
                let Some(e) = &mut self.editor else {
                    return;
                };
                let text = &self.document.texts[index];
                let scale = text.font_size as f32 / TextStyle::Body.font_size();
                let (a, b) = e.field.buffer.selection();
                let anchor = if e.field.buffer.cursor() == a { b } else { a };
                e.field.multiline_click(
                    logical_text_rect(text),
                    ((point.x - text.x) as f32) / scale,
                    ((point.y - text.y) as f32) / scale,
                );
                if extend {
                    let next = e.field.buffer.cursor();
                    e.field.buffer.set_cursor(anchor, false);
                    e.field.buffer.set_cursor(next, true);
                }
            }
        }
    }

    pub fn apply_style(&mut self, hit: Hit) {
        let editing = self.editor.is_some();
        self.sync_text();
        self.begin_change();
        let targets: Vec<Element> = if !self.selection.is_empty() {
            self.selection.clone()
        } else {
            self.selected.into_iter().collect()
        };
        match hit {
            Hit::Color(i) => {
                self.color = i;
                for elem in targets {
                    match elem {
                        Element::Frame(idx) => {
                            if let Some(f) = self.document.frames.get_mut(idx) {
                                f.color = COLORS[i];
                            }
                        }
                        Element::Card(idx) => {
                            if let Some(c) = self.document.cards.get_mut(idx) {
                                c.color = Some(COLORS[i]);
                            }
                        }
                        Element::Text(idx) => {
                            if let Some(t) = self.document.texts.get_mut(idx) {
                                t.color = COLORS[i];
                            }
                        }
                        Element::Stroke(idx) => {
                            if let Some(s) = self.document.strokes.get_mut(idx) {
                                s.color = COLORS[i];
                            }
                        }
                        Element::Connector(idx) => {
                            if let Some(c) = self.document.connectors.get_mut(idx) {
                                c.color = COLORS[i];
                            }
                        }
                    }
                }
            }
            Hit::Width(i) => {
                self.width = i;
                for elem in targets {
                    match elem {
                        Element::Stroke(idx) => {
                            if let Some(s) = self.document.strokes.get_mut(idx) {
                                s.width = WIDTHS[i];
                            }
                        }
                        Element::Connector(idx) => {
                            if let Some(c) = self.document.connectors.get_mut(idx) {
                                c.width = WIDTHS[i];
                            }
                        }
                        _ => {}
                    }
                }
            }
            Hit::FontSize(i) => {
                self.font_size = i;
                for elem in targets {
                    if let Element::Text(idx) = elem {
                        if let Some(text) = self.document.texts.get_mut(idx) {
                            text.font_size = FONT_SIZES[i];
                            update_height(text);
                        }
                    }
                }
            }
            _ => {}
        }
        if !editing {
            self.finish_change();
        }
    }

    pub(super) fn sync_selected_style(&mut self) {
        match self.selected {
            Some(Element::Text(i)) => {
                if let Some(text) = self.document.texts.get(i) {
                    if let Some(index) = COLORS.iter().position(|c| *c == text.color) {
                        self.color = index;
                    }
                    if let Some(index) = FONT_SIZES.iter().position(|s| *s == text.font_size) {
                        self.font_size = index;
                    }
                }
            }
            Some(Element::Stroke(i)) => {
                if let Some(stroke) = self.document.strokes.get(i) {
                    if let Some(index) = COLORS.iter().position(|c| *c == stroke.color) {
                        self.color = index;
                    }
                    if let Some(index) = WIDTHS.iter().position(|w| *w == stroke.width) {
                        self.width = index;
                    }
                }
            }
            Some(Element::Connector(i)) => {
                if let Some(conn) = self.document.connectors.get(i) {
                    if let Some(index) = COLORS.iter().position(|c| *c == conn.color) {
                        self.color = index;
                    }
                    if let Some(index) = WIDTHS.iter().position(|w| *w == conn.width) {
                        self.width = index;
                    }
                }
            }
            Some(Element::Frame(i)) => {
                if let Some(frame) = self.document.frames.get(i) {
                    if let Some(index) = COLORS.iter().position(|c| *c == frame.color) {
                        self.color = index;
                    }
                }
            }
            Some(Element::Card(i)) => {
                if let Some(color) = self.document.cards.get(i).and_then(|c| c.color) {
                    if let Some(index) = COLORS.iter().position(|c| *c == color) {
                        self.color = index;
                    }
                }
            }
            None => {}
        }
    }
}

pub(super) fn logical_text_rect(text: &TextNote) -> Rect {
    let scale = text.font_size as f32 / TextStyle::Body.font_size();
    Rect::from_size(
        0.0,
        0.0,
        text.width as f32 / scale,
        text.height as f32 / scale,
    )
}

fn update_height(text: &mut TextNote) {
    let scale = text.font_size as f32 / TextStyle::Body.font_size();
    let layout = editor::layout(
        &text.text,
        TextStyle::Body,
        (text.width as f32 / scale - 24.0).max(40.0),
    );
    text.height = f64::from((layout.height + 24.0) * scale).clamp(48.0, 1_000_000.0);
}

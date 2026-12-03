//! 在无限画布上记录自由笔记、分区框、有向连线，并可添加对象引用。
use super::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Rect,
    theme::{self, Palette},
    widgets::TextField,
};
use crate::ui::interaction::HitList;
use mochi_core::canvas::{
    AnchorSide, Bounds, CanvasDocument, ConnectorEnd, Frame, Point, Stroke, TextNote,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub mod card_preview;
mod connectors;
mod interaction;
mod painting;
mod selection;
#[cfg(test)]
mod tests;
pub use painting::{layout, paint};

pub const COLORS: [u32; 6] = [0x334155, 0x2563eb, 0xe05252, 0x26966b, 0x9763d2, 0xd99621];
pub const WIDTHS: [f64; 3] = [2.0, 4.0, 8.0];
pub const FONT_SIZES: [f64; 3] = [16.0, 24.0, 36.0];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Frame,
    Connector,
    Pen,
    Text,
    Eraser,
    Hand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Element {
    Frame(usize),
    Card(usize),
    Text(usize),
    Stroke(usize),
    Connector(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignMode {
    Left,
    CenterH,
    Right,
    Top,
    CenterV,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    Text(usize),
    ConnectorLabel(usize),
    FrameTitle(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Gesture {
    Pan {
        pointer: (f32, f32),
        viewport: (f64, f64),
    },
    Draw,
    Erase(Point),
    Move {
        previous: Point,
        frame_children: Vec<Element>,
    },
    Marquee {
        start: Point,
        current: Point,
        base: Vec<Element>,
    },
    Resize,
    ResizeCorner {
        element: Element,
        corner: ResizeCorner,
        anchor: Point,
    },
    Connect {
        from: ConnectorEnd,
        start_world: Point,
        current: Point,
        snap_target: Option<(String, AnchorSide, Point)>,
    },
    ReconnectEnd {
        index: usize,
        is_to: bool,
        current: Point,
        snap_target: Option<(String, AnchorSide, Point)>,
    },
    CreateFrame {
        start: Point,
        current: Point,
    },
    TextSelect,
}

#[derive(Debug, Clone)]
pub struct TextEditor {
    pub kind: EditKind,
    pub index: usize,
    pub field: TextField,
}

#[derive(Debug, Clone)]
pub struct State {
    pub document: CanvasDocument,
    pub tool: Tool,
    pub color: usize,
    pub width: usize,
    pub font_size: usize,
    pub selected: Option<Element>,
    pub selection: Vec<Element>,
    pub editor: Option<TextEditor>,
    pub grid: bool,
    pub workspace_root: Option<PathBuf>,
    pub canvas_path: Option<PathBuf>,
    pub(super) hover_pointer: Option<(f32, f32)>,
    pub(super) preview_cache: Arc<Mutex<card_preview::PreviewCache>>,
    pub(super) gesture: Option<Gesture>,
    pub(super) draft: Option<Stroke>,
    pub(super) checkpoint: Option<CanvasDocument>,
    pub(super) undo: Vec<CanvasDocument>,
    pub(super) redo: Vec<CanvasDocument>,
}

impl PartialEq for State {
    fn eq(&self, other: &Self) -> bool {
        self.document == other.document
            && self.tool == other.tool
            && self.color == other.color
            && self.width == other.width
            && self.font_size == other.font_size
            && self.selected == other.selected
            && self.selection == other.selection
            && self.grid == other.grid
            && self.gesture == other.gesture
            && self.draft == other.draft
            && self
                .editor
                .as_ref()
                .map(|e| (e.kind, e.index, e.field.text(), e.field.buffer.cursor()))
                == other
                    .editor
                    .as_ref()
                    .map(|e| (e.kind, e.index, e.field.text(), e.field.buffer.cursor()))
    }
}

impl State {
    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        Ok(Self {
            document: mochi_core::canvas::parse(raw)?,
            tool: Tool::Select,
            color: 0,
            width: 1,
            font_size: 1,
            selected: None,
            selection: Vec::new(),
            editor: None,
            grid: true,
            workspace_root: None,
            canvas_path: None,
            hover_pointer: None,
            preview_cache: Arc::new(Mutex::new(card_preview::PreviewCache::default())),
            gesture: None,
            draft: None,
            checkpoint: None,
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    pub fn set_context_paths(
        &mut self,
        workspace_root: Option<PathBuf>,
        canvas_path: Option<PathBuf>,
    ) {
        if self.workspace_root != workspace_root {
            self.workspace_root = workspace_root;
        }
        if self.canvas_path != canvas_path {
            self.canvas_path = canvas_path;
        }
    }

    pub(super) fn effective_workspace_root(&self) -> Option<PathBuf> {
        if let Some(root) = &self.workspace_root {
            return Some(root.clone());
        }
        let path = self.canvas_path.as_deref()?;
        for ancestor in path.ancestors().skip(1) {
            if ancestor.join(".mochi").is_dir() {
                return Some(ancestor.to_path_buf());
            }
        }
        path.parent().map(std::path::Path::to_path_buf)
    }

    pub fn serialized(&self) -> anyhow::Result<String> {
        mochi_core::canvas::serialize(&self.document)
    }

    pub fn add_references(
        &mut self,
        urls: impl IntoIterator<Item = String>,
    ) -> anyhow::Result<usize> {
        self.finish_editing();
        let mut next = self.document.clone();
        let before = next.cards.len();
        for url in urls {
            next.add_mochi_reference(url)?;
        }
        for (offset, card) in next.cards[before..].iter_mut().enumerate() {
            card.x = next.viewport.x + 48.0 + offset as f64 * 32.0;
            card.y = next.viewport.y + 48.0 + offset as f64 * 32.0;
        }
        self.begin_change();
        self.document = next;
        self.finish_change();
        Ok(self.document.cards.len() - before)
    }

    pub fn add_quoted_excerpt(
        &mut self,
        source_url: String,
        excerpt: String,
    ) -> anyhow::Result<usize> {
        self.finish_editing();
        let mut next = self.document.clone();
        let note_idx = next.add_quoted_excerpt(source_url, excerpt)?;
        if let Some(note) = next.texts.get(note_idx) {
            next.viewport.x = (note.x - 400.0).max(-100_000.0);
            next.viewport.y = (note.y - 80.0).max(-100_000.0);
        }
        self.begin_change();
        self.document = next;
        self.selected = Some(Element::Text(note_idx));
        self.selection = vec![Element::Text(note_idx)];
        self.finish_change();
        Ok(note_idx)
    }

    pub fn world(&self, body: Rect, x: f32, y: f32) -> Point {
        let v = &self.document.viewport;
        Point {
            x: v.x + f64::from(x - body.left) / v.zoom,
            y: v.y + f64::from(y - body.top) / v.zoom,
        }
    }

    pub fn screen_rect(&self, body: Rect, b: Bounds) -> Rect {
        let v = &self.document.viewport;
        Rect::new(
            body.left + ((b.left - v.x) * v.zoom) as f32,
            body.top + ((b.top - v.y) * v.zoom) as f32,
            body.left + ((b.right - v.x) * v.zoom) as f32,
            body.top + ((b.bottom - v.y) * v.zoom) as f32,
        )
    }

    pub fn zoom_at(&mut self, body: Rect, x: f32, y: f32, factor: f64) -> bool {
        if !factor.is_finite() || factor <= 0.0 || self.gesture.is_some() {
            return false;
        }
        let v = &mut self.document.viewport;
        let old_zoom = v.zoom;
        let next =
            (old_zoom * factor).clamp(mochi_core::canvas::MIN_ZOOM, mochi_core::canvas::MAX_ZOOM);
        if (next - old_zoom).abs() < f64::EPSILON {
            return false;
        }
        let pan_x = crate::ui::zoom::anchored_pan_f64(
            -v.x * old_zoom,
            old_zoom,
            next,
            f64::from(x - body.left),
        );
        let pan_y = crate::ui::zoom::anchored_pan_f64(
            -v.y * old_zoom,
            old_zoom,
            next,
            f64::from(y - body.top),
        );
        v.zoom = next;
        v.x = -pan_x / next;
        v.y = -pan_y / next;
        true
    }

    pub fn reset_view(&mut self) -> bool {
        let changed = self.document.viewport != Default::default();
        self.document.viewport = Default::default();
        changed
    }

    pub fn fit_to_content(&mut self, body: Rect) -> bool {
        let Some(b) = self.document.bounds() else {
            return self.reset_view();
        };
        if body.is_empty() {
            return false;
        }
        let zoom = (f64::from((body.width() - 80.0).max(1.0)) / (b.right - b.left).max(1.0))
            .min(f64::from((body.height() - 80.0).max(1.0)) / (b.bottom - b.top).max(1.0))
            .clamp(mochi_core::canvas::MIN_ZOOM, 1.0);
        self.document.viewport = mochi_core::canvas::Viewport {
            x: (b.left + b.right) / 2.0 - f64::from(body.width()) / (2.0 * zoom),
            y: (b.top + b.bottom) / 2.0 - f64::from(body.height()) / (2.0 * zoom),
            zoom,
        };
        true
    }

    pub fn bounds(&self, element: Element) -> Option<Bounds> {
        match element {
            Element::Frame(i) => self.document.frames.get(i).map(Frame::bounds),
            Element::Card(i) => self.document.cards.get(i).map(|c| Bounds {
                left: c.x,
                top: c.y,
                right: c.x + c.width,
                bottom: c.y + c.height,
            }),
            Element::Text(i) => self.document.texts.get(i).map(TextNote::bounds),
            Element::Stroke(i) => self.document.strokes.get(i).and_then(Stroke::bounds),
            Element::Connector(i) => self
                .document
                .connectors
                .get(i)
                .and_then(|c| self.document.connector_bounds(c)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    AddReference,
    ZoomOut,
    ZoomIn,
    ResetZoom,
    FitContent,
    Surface,
    Tool(Tool),
    Color(usize),
    Width(usize),
    FontSize(usize),
    Align(AlignMode),
    Undo,
    Redo,
    Delete,
    Grid,
    EditText,
    Resize,
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub body: Rect,
    pub entries: Vec<(Rect, Hit)>,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.entries).last_at(x, y).map(|(_, h)| *h)
    }
}

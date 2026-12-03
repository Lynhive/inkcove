use super::Rect;

/// Geometry, visibility override and row position travel together when panes switch.
#[derive(Clone, Copy, Default)]
pub(super) struct Viewport {
    pub area: Rect,
    pub toggle: Rect,
    pub visible: Option<bool>,
    pub scroll: usize,
    pub wheel_remainder: f32,
}

impl Viewport {
    pub fn set_scroll(&mut self, row: usize) {
        self.scroll = row;
        self.wheel_remainder = 0.0;
    }
}

#[derive(Default)]
pub(super) struct State {
    pub viewport: Viewport,
    pub default_visible: Option<bool>,
    pub toggle_hover: bool,
    pub sidebar_active: bool,
    pub sidebar_tabs: Option<(Rect, Rect)>,
}

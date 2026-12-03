//! 插入表格用的 10 × 10 选择器。
use super::{
    draw::{DrawList, TextStyle},
    layout::Rect,
    theme::{self, Palette},
};
#[derive(Clone, Debug)]
pub struct Picker {
    pub rect: Rect,
    pub rows: usize,
    pub cols: usize,
    pub dragging: bool,
}
impl Picker {
    pub fn open(x: f32, y: f32, viewport: Rect) -> Self {
        let width = 224.0;
        let height = 282.0;
        let x = x.min(viewport.right - width - 8.0).max(viewport.left + 8.0);
        let y = y
            .min(viewport.bottom - height - 8.0)
            .max(viewport.top + 8.0);
        Self {
            rect: Rect::from_size(x, y, width, height),
            rows: 3,
            cols: 3,
            dragging: false,
        }
    }
    pub fn grid_rect(&self) -> Rect {
        Rect::from_size(self.rect.left + 12.0, self.rect.top + 38.0, 200.0, 200.0)
    }
    pub fn quick_rect(&self) -> Rect {
        Rect::new(
            self.rect.left + 12.0,
            self.rect.bottom - 38.0,
            self.rect.right - 12.0,
            self.rect.bottom - 10.0,
        )
    }
    pub fn cell_rect(&self, row: usize, col: usize) -> Rect {
        Rect::from_size(
            self.rect.left + 12.0 + (col - 1) as f32 * 20.0,
            self.rect.top + 38.0 + (row - 1) as f32 * 20.0,
            16.0,
            16.0,
        )
    }
    pub fn grid_hit(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        let grid = self.grid_rect();
        if !grid.contains(x, y) {
            return None;
        }
        let col = ((x - grid.left) / 20.0).floor().clamp(0.0, 9.0) as usize + 1;
        let row = ((y - grid.top) / 20.0).floor().clamp(0.0, 9.0) as usize + 1;
        Some((row, col))
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        if self.quick_rect().contains(x, y) {
            return Some((3, 3));
        }
        self.grid_hit(x, y)
    }
    pub fn drag_to(&mut self, x: f32, y: f32) -> bool {
        let grid = self.grid_rect();
        let col = ((x - grid.left) / 20.0).floor().clamp(0.0, 9.0) as usize + 1;
        let row = ((y - grid.top) / 20.0).floor().clamp(0.0, 9.0) as usize + 1;
        let changed = self.rows != row || self.cols != col;
        self.rows = row;
        self.cols = col;
        changed
    }
    pub fn hover(&mut self, x: f32, y: f32) -> bool {
        if self.dragging {
            return self.drag_to(x, y);
        }
        if let Some((rows, cols)) = self.hit(x, y) {
            let changed = self.rows != rows || self.cols != cols;
            self.rows = rows;
            self.cols = cols;
            changed
        } else {
            false
        }
    }
    pub fn paint(&self, list: &mut DrawList, p: &Palette) {
        list.rounded_rect(self.rect, 10.0, p.surface);
        list.rounded_border(self.rect, 10.0, p.border);
        list.text(
            Rect::new(
                self.rect.left + 12.0,
                self.rect.top + 6.0,
                self.rect.right - 12.0,
                self.rect.top + 32.0,
            ),
            mochi_i18n::message(
                "ui.table_picker.insert",
                &[
                    ("rows", self.rows.to_string()),
                    ("cols", self.cols.to_string()),
                ],
            ),
            TextStyle::Label,
            p.foreground,
        );
        for row in 1..=10 {
            for col in 1..=10 {
                let active = row <= self.rows && col <= self.cols;
                let rect = self.cell_rect(row, col);
                list.rounded_rect(
                    rect,
                    3.0,
                    if active {
                        theme::mix(p.accent, p.surface, 0.25)
                    } else {
                        p.background
                    },
                );
                list.rounded_border(rect, 3.0, if active { p.accent } else { p.border });
            }
        }
        let quick = Rect::new(
            self.rect.left + 12.0,
            self.rect.bottom - 38.0,
            self.rect.right - 12.0,
            self.rect.bottom - 10.0,
        );
        list.rounded_border(quick, 5.0, p.border);
        list.text(
            quick,
            mochi_i18n::message(
                "ui.table_picker.quick_insert",
                &[("rows", "3".to_owned()), ("cols", "3".to_owned())],
            ),
            TextStyle::Label,
            p.foreground,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_visible_grid_cell_inserts_its_displayed_dimensions() {
        let mut picker = Picker::open(890.0, 590.0, Rect::new(0.0, 0.0, 900.0, 600.0));
        assert!(picker.rect.right <= 900.0 && picker.rect.bottom <= 600.0);
        for row in 1..=10 {
            for col in 1..=10 {
                let cell = picker.cell_rect(row, col);
                assert_eq!(
                    picker.hit(cell.left + 8.0, cell.top + 8.0),
                    Some((row, col))
                );
                picker.hover(cell.left + 8.0, cell.top + 8.0);
                assert_eq!((picker.rows, picker.cols), (row, col));
            }
        }
    }

    #[test]
    fn grid_hit_is_gapless_across_every_4px_gutter_and_supports_drag_clamping() {
        let mut picker = Picker::open(100.0, 100.0, Rect::new(0.0, 0.0, 900.0, 600.0));
        let grid = picker.grid_rect();
        for row in 1..=10 {
            for col in 1..=10 {
                let cell = picker.cell_rect(row, col);
                // 4px gap immediately to the right and bottom of each 16x16 cell
                for gx in [cell.right + 0.5, cell.right + 2.0, cell.right + 3.5] {
                    for gy in [cell.bottom + 0.5, cell.bottom + 2.0, cell.bottom + 3.5] {
                        assert!(grid.contains(gx, gy));
                        assert_eq!(picker.hit(gx, gy), Some((row, col)));
                    }
                }
            }
        }
        picker.dragging = true;
        picker.hover(grid.right + 40.0, grid.bottom + 40.0);
        assert_eq!((picker.rows, picker.cols), (10, 10));
        picker.hover(grid.left - 20.0, grid.top - 20.0);
        assert_eq!((picker.rows, picker.cols), (1, 1));
    }
}

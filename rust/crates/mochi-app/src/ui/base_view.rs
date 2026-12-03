//! 由架构定义驱动、可编辑的多维表格。持久化时使用 mochi-core 的 .mcb 解析器。

mod board;
mod date_time_input;
mod date_time_picker;
mod detail;
mod geometry;
mod grid;
mod menus;
mod models;
mod mutations;
mod painting;
mod pointer;
mod popup_actions;
mod popup_geometry;
#[cfg(test)]
mod presentation_tests;
mod queries;
mod state;
mod toolbar;
#[cfg(test)]
mod toolbar_tests;
mod views;

use detail::{detail_height, paint_detail};
pub use geometry::layout;
use geometry::{display_width, grid_row_height, type_name, width};
#[allow(unused_imports)]
pub use models::ReferenceCandidate;
pub use models::{
    Action, AiCellContext, CellEditMode, DateTimePart, DetailBodyEditor, Edit, Hit, InlineCellEdit,
    InsertDirection, Layout, Prompt, State,
};
use models::{
    Choice, DateTimePicker, Drag, MenuItem, Popup, AUTO_MAX_ROW_HEIGHTS, COLORS,
    DEFAULT_AUTO_MAX_ROW_HEIGHT, DEFAULT_GRID_ROW_HEIGHT, GRID_ROW_HEIGHTS, OPERATORS, TYPES,
};
use painting::cell;
#[cfg(test)]
use painting::option_color;
pub use painting::{paint, paint_modal};

use super::overlay_scrollbar::{Axis, Bar, Interaction};
use super::{
    draw::{DrawList, TextStyle},
    layout::Rect,
    text,
    theme::{self, Palette},
};
use chrono::{Datelike, Local, NaiveDate, Timelike};
use mochi_core::base::*;
use mochi_core::object_reference::ObjectReference;
use serde_json::{json, Value};

pub(super) fn table_cell_padding() -> f32 {
    crate::ui::settings_values::number("tables.cellPadding", 10.0).clamp(0.0, 32.0)
}

pub(super) fn table_border_width() -> f32 {
    crate::ui::settings_values::number("tables.borderWidth", 1.0).clamp(0.0, 6.0)
}

pub(super) fn board_card_radius() -> f32 {
    crate::ui::settings_values::number("tables.boardCardRadius", 8.0).clamp(0.0, 24.0)
}

pub fn col_letters(mut index: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (index % 26) as u8) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

pub fn cell_coordinate_label(s: &State, record: usize, field: usize) -> String {
    let col_pos = s
        .visible_fields()
        .iter()
        .position(|&f| f == field)
        .unwrap_or(field);
    let row_pos = s
        .visible_records()
        .iter()
        .position(|&r| r == record)
        .unwrap_or(record);
    format!("{}{}", col_letters(col_pos), row_pos + 1)
}

pub(super) fn rect_border_2px(list: &mut DrawList, rect: Rect, color: u32) {
    let w = 2.0f32.min(rect.width() * 0.5).min(rect.height() * 0.5);
    if w <= 0.0 || rect.is_empty() {
        return;
    }
    list.rect(
        Rect::new(rect.left, rect.top, rect.right, rect.top + w),
        color,
    );
    list.rect(
        Rect::new(rect.left, rect.bottom - w, rect.right, rect.bottom),
        color,
    );
    list.rect(
        Rect::new(rect.left, rect.top + w, rect.left + w, rect.bottom - w),
        color,
    );
    list.rect(
        Rect::new(rect.right - w, rect.top + w, rect.right, rect.bottom - w),
        color,
    );
}

pub(super) fn table_reference_row_height() -> f32 {
    (TextStyle::Table.line_height() + 8.0).max(34.0)
}

pub(super) fn progress_regions(cell: Rect) -> (Rect, Rect) {
    let padding = table_cell_padding().min(cell.width().max(0.0) / 2.0);
    let inner_left = cell.left + padding;
    let inner_right = (cell.right - padding).max(inner_left);
    let input_left = (inner_right - 49.0).max(inner_left);
    let input = Rect::new(input_left, cell.top + 5.0, inner_right, cell.bottom - 5.0);
    let bar = Rect::new(
        inner_left,
        cell.top + 15.0,
        (input_left - 6.0).max(inner_left),
        cell.top + 23.0,
    );
    (bar, input)
}

pub(super) fn table_border(list: &mut DrawList, rect: Rect, color: u32) {
    let width = table_border_width()
        .min(rect.width() / 2.0)
        .min(rect.height() / 2.0);
    if width <= 0.0 || rect.is_empty() {
        return;
    }
    if width <= 1.0 {
        list.rounded_border(rect, 0.0, color);
        return;
    }
    list.rect(
        Rect::new(rect.left, rect.top, rect.right, rect.top + width),
        color,
    );
    list.rect(
        Rect::new(rect.left, rect.bottom - width, rect.right, rect.bottom),
        color,
    );
    list.rect(
        Rect::new(
            rect.left,
            rect.top + width,
            rect.left + width,
            rect.bottom - width,
        ),
        color,
    );
    list.rect(
        Rect::new(
            rect.right - width,
            rect.top + width,
            rect.right,
            rect.bottom - width,
        ),
        color,
    );
}

#[cfg(test)]
mod board_and_cursor_tests;
#[cfg(test)]
mod tests;

//! 编辑几何在 ui::live，富文本编辑事务在 ui::rich。

mod cache;
mod callouts;
mod geometry;
mod html_blocks;
mod image_geometry;
mod inline_images;
mod layout_engine;
mod models;
mod painting;
mod parsing;
mod table_cells;

pub use cache::LayoutCache;
pub(crate) use cache::{html_cell_content, parse_html_table_cells, HtmlCellContent};
use cache::{parse_html_table, WrappedLine};
#[cfg(test)]
use cache::{MAX_WRAPPED_BYTES, MAX_WRAPPED_ENTRIES};
pub use callouts::{callout_body_start, callout_label_ranges, quote_prefix, CalloutKind};
pub use geometry::{
    code_card_colors, code_card_height, code_header_height, code_pad_y, code_show_title,
    table_column_width, Decoration, Heading, ImageSizer, LaidOutLine, Layout, CHECKBOX_SIZE,
    IMAGE_PLACEHOLDER_HEIGHT, TABLE_CELL_MIN_WIDTH,
};
use geometry::{
    code_line_number_width, code_margin, code_pad_x, code_radius, code_scrollbar_height,
    layout_table_cell_with_references, table_cells_height, table_margin,
};
#[cfg(test)]
pub use geometry::{layout, TABLE_ROW_HEIGHT};
#[allow(unused_imports)]
pub use geometry::{CODE_BG, CODE_BORDER, CODE_FG, CODE_HEADER_BG, CODE_HEADER_H};
#[cfg(test)]
use geometry::{CODE_MARGIN, TABLE_MARGIN};
pub use image_geometry::image_frame;
pub(crate) use image_geometry::image_local_frame;
use inline_images::wrap_inline_images;
#[allow(unused_imports)]
pub use inline_images::{inline_image_frames, inline_image_run_frame, InlineImageLayout};
pub(crate) use layout_engine::layout_editor_chunk_with_priority;
#[cfg(test)]
pub use layout_engine::{layout_editor, layout_editor_cached, layout_editor_chunk, layout_live};
pub use layout_engine::{
    layout_editor_cached_with_references, layout_editor_with_references,
    layout_live_with_references, LayoutProgress,
};
use models::{
    block_gap, list_indent, max_line_width, padding_bottom, padding_top, padding_x, quote_bar,
    quote_indent,
};
#[cfg(test)]
pub use models::{parse, parse_count, reset_parse_count};
pub use models::{Block, Parsed, RangedBlock};
pub use painting::{
    card_width, code_body_rect, code_horizontal_overflow, code_scrollbar, content_width,
    paint_export_in, paint_in, paint_in_indexed, resolve_image_src,
};
#[cfg(test)]
pub use painting::{max_scroll, paint};
#[cfg(test)]
use parsing::split_table_row;
pub use parsing::{fence_open, parse_ranged};
pub(crate) use parsing::{inline_code_spans, inline_comment_spans, table_cell_ranges};
#[allow(unused_imports)]
pub(crate) use table_cells::extract_cell_image_srcs;

use super::draw::{DrawList, TextStyle};
use super::highlight;
use super::layout::Rect;
use super::text::{self, Emphasis, Run};
use super::theme::{self, Palette};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

#[cfg(test)]
thread_local! {
    static PARSE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod locator_tests;

#[cfg(test)]
mod source_mapping_regressions;

#[cfg(test)]
mod footnote_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod quote_callout_tests;

#[cfg(test)]
mod wave2_integration_tests;

#[cfg(test)]
mod html_compat_tests;

#[cfg(test)]
mod reference_tests;

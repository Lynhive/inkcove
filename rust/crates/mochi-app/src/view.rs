//! 绘制、点击和滚动共用 MainContent::resolve，避免内容路由分叉。

mod code_scroll;
#[cfg(test)]
mod code_scroll_tests;
mod content;
mod document_decorations;
mod document_embeds;
mod document_geometry;
mod document_input;
mod document_layout;
mod document_paint;
mod document_progress;
mod home_pane;
mod keyboard;
pub mod vk;
mod outline_colors;
mod progressive_loading;
mod script_buttons;
mod source_pane;

pub use content::{placeholder, placeholder_text, MainContent, TabFacts};
pub use document_embeds::EmbedAction;
pub use home_pane::HomePane;
use keyboard::content_hash;
pub use keyboard::KeyOutcome;
pub use source_pane::SourcePane;

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use mochi_core::analytics::HomeAnalytics;

use crate::ui::chrome::{ChromeState, WorkspaceView};
use crate::ui::draw::{DrawList, TextStyle};
use crate::ui::editor::{self, TextBuffer};
use crate::ui::layout::Rect;
use crate::ui::theme::{self, Palette};
use crate::ui::{document, home, live};
mod document_chunks;
#[cfg(test)]
mod home_tests;

#[cfg(test)]
mod locator_tests;

// ---------- 首页 ----------

// ---------- 渲染文档 ----------

/// 已渲染且可编辑的文档；富文本编辑事务会保留原始源码。
///
/// 排版按 (标签, 宽度, 内容指纹, 光标所在块) 缓存，避免长文档每帧全量逐字断行。
/// 光标在同一块内左右移动时不触发重排；跨块、编辑或宽度变化时才重新排版。
#[derive(Default)]
pub struct DocPane {
    pub embeds: crate::ui::ai_embeds::Pool,
    embed_cache: std::cell::RefCell<document_embeds::Cache>,
    chunk_plan: Option<crate::ui::large_document::Plan>,
    chunk_index: usize,
    chunk_positions: HashMap<PathBuf, usize>,
    full_documents: std::collections::HashSet<PathBuf>,
    layout_blocks: std::ops::Range<usize>,
    title_hidden: bool,
    table_offsets: HashMap<PathBuf, HashMap<usize, f32>>,
    table_widths: HashMap<PathBuf, HashMap<usize, Vec<f32>>>,
    /// 只访问当前或刚结束预览的表格，常规绘制无需扫描整篇文档。
    table_preview_block: Option<usize>,
    /// 仅在“横向滚动条”模式下使用的代码块滚动偏移。
    code_offsets: HashMap<PathBuf, HashMap<usize, f32>>,
    code_view_width: f32,
    tail_height: f32,
    code_document: PathBuf,
    code_state: crate::ui::code_blocks::State,
    outline_color_document: Option<PathBuf>,
    outline_color_retry_at: Option<std::time::Instant>,
    outline_colors: Vec<mochi_core::sidecars::HeadingColor>,
    outline_color_generation: Option<(bool, u64)>,
    outline_color_starts: HashMap<usize, u32>,
    outline_color_headings: Vec<usize>,
    live: live::LiveLayout,
    pub(crate) progress_drag: Option<document_progress::ProgressDrag>,
    /// 每个块各自缓存换行结果。调用 `invalidate()` 后仍会保留缓存，
    /// 因此重组文档时，输入一个块的内容仍可复用其他未变段落的结果。
    layout_cache: document::LayoutCache,
    mapping_cache: live::MappingCache,
    #[allow(clippy::type_complexity)]
    key: Option<(usize, u32, usize, (bool, u64), Option<usize>)>,
    progressive: bool,
    complete: bool,
    loading: Option<document::LayoutProgress>,
    loading_caret: Option<usize>,
    background_headers: Vec<usize>,
    /// 上下移动光标时保持不变的目标横坐标（相对内容区左缘）。
    desired_x: f32,
    /// 当前文档所在目录：相对路径的图片按它解析。
    base_dir: Option<PathBuf>,
    image_sizes: document_layout::ImageSizes,
    props_collapsed: std::collections::HashSet<PathBuf>,
    props_editing: Option<(PathBuf, crate::ui::properties_header::EditingSnapshot)>,
    props_hover: Option<crate::ui::properties_header::Hit>,
    folded_headings: HashMap<PathBuf, std::collections::HashSet<usize>>,
    inline_zones: Vec<(std::ops::Range<usize>, f32)>,
    inline_zone_anchors: Vec<f32>,
}

// ---------- 源码编辑面 ----------

#[cfg(test)]
mod tests;

#[cfg(test)]
mod object_link_tests;

//! Public document layout entry points and resumable progress.
use super::*;

/// 阅读/导出布局：Markdown 分隔行会被折叠。
/// `active` 可选地暴露某一个块的源码。
pub fn layout_live(
    blocks: &[RangedBlock],
    source: &str,
    active: Option<usize>,
    width: f32,
    images: ImageSizer,
) -> Layout {
    layout_document(blocks, source, active, width, images, false)
}

/// 编辑布局为源码空行保留一个稳定、可命中的行，让光标能进入空文档，
/// 连续按 Enter 产生的空行也能逐行导航。
pub fn layout_editor(
    blocks: &[RangedBlock],
    source: &str,
    active: Option<usize>,
    width: f32,
    images: ImageSizer,
) -> Layout {
    layout_document(blocks, source, active, width, images, true)
}

pub fn layout_live_with_references(
    blocks: &[RangedBlock],
    source: &str,
    active: Option<usize>,
    width: f32,
    images: ImageSizer,
    references: &text::ReferenceContext,
) -> Layout {
    layout_document_with_cache(
        blocks, source, active, width, images, false, None, references,
    )
}

pub fn layout_editor_with_references(
    blocks: &[RangedBlock],
    source: &str,
    active: Option<usize>,
    width: f32,
    images: ImageSizer,
    references: &text::ReferenceContext,
) -> Layout {
    layout_document_with_cache(
        blocks, source, active, width, images, true, None, references,
    )
}

/// 编辑器布局的可续跑状态。`y` 是布局循环使用的绝对文档游标（已含顶部
/// 内边距）；当外部对已折叠代码的调整改变了已生成内容的高度时，调用方
/// 可以在分段之间平移它。
#[derive(Debug, Clone)]
pub struct LayoutProgress {
    pub next_block: usize,
    pub y: f32,
    pub previous_bottom: f32,
    pub has_rendered_block: bool,
    pub(in super::super) started: bool,
    pub(in super::super) finished: bool,
    pub(in super::super) prepared: bool,
    pub(in super::super) has_content: bool,
    pub(in super::super) panel_events: Vec<PanelEvent>,
    pub(in super::super) panel_event_cursor: usize,
    pub(in super::super) panel_depth: usize,
    pub(in super::super) closed_panels: usize,
    pub(in super::super) align_events: Vec<AlignEvent>,
    pub(in super::super) align_event_cursor: usize,
    pub(in super::super) align_stack: Vec<crate::ui::draw::Align>,
    pub(super) heading_separator_end: usize,
    pub(super) stable_ids: Option<crate::ui::block_markers::StableIdIndex>,
    pub(super) collapsed_callouts: Vec<usize>,
}

#[derive(Debug, Clone)]
pub(in super::super) struct PanelEvent {
    pub(in super::super) offset: usize,
    pub(in super::super) starts: bool,
    pub(in super::super) closed: bool,
}

#[derive(Debug, Clone)]
pub(in super::super) struct AlignEvent {
    pub(in super::super) offset: usize,
    pub(in super::super) starts: bool,
    pub(in super::super) align: crate::ui::draw::Align,
}

impl Default for LayoutProgress {
    fn default() -> Self {
        Self {
            next_block: 0,
            y: padding_top(),
            previous_bottom: 0.0,
            has_rendered_block: false,
            started: false,
            finished: false,
            prepared: false,
            has_content: false,
            panel_events: Vec::new(),
            panel_event_cursor: 0,
            panel_depth: 0,
            closed_panels: 0,
            align_events: Vec::new(),
            align_event_cursor: 0,
            align_stack: Vec::new(),
            heading_separator_end: 0,
            stable_ids: None,
            collapsed_callouts: Vec::new(),
        }
    }
}

impl LayoutProgress {
    pub fn shift_y(&mut self, delta: f32) {
        self.y += delta;
    }

    pub fn is_complete(&self, block_count: usize) -> bool {
        self.next_block >= block_count && self.finished
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// 可编辑文档窗格使用的缓存变体。`layout_editor` 仍是小而免分配的
/// API，供测试和导出助手使用。
pub fn layout_editor_cached(
    blocks: &[RangedBlock],
    source: &str,
    active: Option<usize>,
    width: f32,
    images: ImageSizer,
    cache: &mut LayoutCache,
) -> Layout {
    layout_editor_cached_with_references(
        blocks,
        source,
        active,
        width,
        images,
        cache,
        &text::ReferenceContext::new(source),
    )
}

pub fn layout_editor_cached_with_references(
    blocks: &[RangedBlock],
    source: &str,
    active: Option<usize>,
    width: f32,
    images: ImageSizer,
    cache: &mut LayoutCache,
    references: &text::ReferenceContext,
) -> Layout {
    cache.update_references(references);
    cache.prepare();
    let layout = layout_document_with_cache(
        blocks,
        source,
        active,
        width,
        images,
        true,
        Some(cache),
        references,
    );
    cache.finish_generation();
    layout
}

/// 在 `budget` 内尽量完整地布局块，只返回新产出的行和标题。
/// 返回的坐标是绝对文档坐标，调用方可直接追加到现有 `Layout`。
/// 块总是原子产出；截止时间只在块与块之间检查，绝不截断某块的行。
pub fn layout_editor_chunk(
    blocks: &[RangedBlock],
    source: &str,
    width: f32,
    images: ImageSizer,
    cache: &mut LayoutCache,
    progress: &mut LayoutProgress,
    budget: Duration,
) -> Layout {
    let references = if progress.started {
        cache.references.clone()
    } else {
        text::ReferenceContext::new(source)
    };
    layout_editor_chunk_with_references(
        blocks,
        source,
        width,
        images,
        cache,
        progress,
        budget,
        &references,
    )
}

pub fn layout_editor_chunk_with_references(
    blocks: &[RangedBlock],
    source: &str,
    width: f32,
    images: ImageSizer,
    cache: &mut LayoutCache,
    progress: &mut LayoutProgress,
    budget: Duration,
    references: &text::ReferenceContext,
) -> Layout {
    layout_editor_chunk_with_priority(
        blocks, source, width, images, cache, progress, budget, references, None,
    )
}

pub(crate) fn layout_editor_chunk_with_priority(
    blocks: &[RangedBlock],
    source: &str,
    width: f32,
    images: ImageSizer,
    cache: &mut LayoutCache,
    progress: &mut LayoutProgress,
    budget: Duration,
    references: &text::ReferenceContext,
    priority_through: Option<usize>,
) -> Layout {
    if progress.finished {
        return Layout::default();
    }
    if !progress.started {
        cache.update_references(references);
        cache.prepare();
        progress.started = true;
    }
    // The one-time source scan is metadata preparation, not layout work. Build it before
    // starting the slice clock so the first visible chunks can include nearby body text
    // and remain editable while the rest of a large document is still loading.
    if progress.stable_ids.is_none() {
        progress.stable_ids = Some(crate::ui::block_markers::StableIdIndex::new(source));
    }
    let deadline = Instant::now() + budget;
    let layout = layout_document_chunk_with_cache(
        blocks,
        source,
        None,
        width,
        images,
        true,
        Some(cache),
        progress,
        Some(deadline),
        references,
        priority_through,
    );
    if progress.next_block >= blocks.len() {
        cache.finish_generation();
        progress.finished = true;
    }
    layout
}

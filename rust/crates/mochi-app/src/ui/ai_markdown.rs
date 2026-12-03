//! 只读的 GFM 布局，用于显示 AI 消息。不访问浏览器或文件，也不写入源码。

mod builder;
mod cache;
mod interaction;
mod models;
mod parsing;
mod rich;
mod shared_vec;

use builder::Builder;
pub use cache::{layout, layout_streaming};
use cache::{Cache, StreamingCache};
#[cfg(test)]
use cache::{CACHE_BYTES, CACHE_ENTRIES};
use models::{
    collect_inline_parts, horizontal_distance, inline_parts, inline_runs, utf8_boundary,
    vertical_distance, CopyTarget, InlinePart, Item, Kind, LinkTarget, Node, Tone,
};
pub use models::{
    BreakBefore, CopyKind, CopyPayload, Layout, Offsets, ScrollId, ScrollRegion, SelectableText,
    TextPoint,
};
use parsing::{normalize_math_delimiters, parse, table_payload};
pub use rich::{page_id, set_image_size, set_workspace_root, UiAction, UI_PREFIX};
pub use shared_vec::SharedVec;

use super::{
    draw::{Align, DrawList, TextStyle},
    highlight,
    icons::Icon,
    layout::Rect,
    text::{self, Emphasis, Run},
    theme::{self, Palette},
};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::{cell::RefCell, collections::VecDeque, ops::Range, rc::Rc, sync::OnceLock};

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
    static STREAMING_CACHE: RefCell<StreamingCache> = RefCell::new(StreamingCache::default());
}

#[cfg(test)]
mod rich_tests;
#[cfg(test)]
mod tests;

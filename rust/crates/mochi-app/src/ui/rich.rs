//! 保源码的富文本事务。偏移永远指向 UTF-8 边界；
//! 隐藏语法绝不当键盘导航的停靠点。

mod color;
mod editing;
mod mapping;
mod selection;
mod storage;
mod wrapping;
pub(crate) use wrapping::wrap_selection;

pub use color::clear_color;
pub use editing::{apply_format, code_body, compose, delete, enter, indent, insert, insert_parsed};
pub(crate) use editing::{apply_inline_format, enter_after_block, enter_after_table};
pub use mapping::{body_range, Mapping};
pub use selection::selected_markdown;
pub use storage::UnitList;
use storage::{
    MappingData, UnitBuilder, UnitChunk, UnitData, UnitText, Wrapper, WrapperData, WrapperList,
};
#[allow(unused_imports)]
pub use storage::{TextRef, Unit, UnitIter};

use std::ops::Range;
use std::rc::Rc;

use super::{
    document::{Block, Parsed, RangedBlock},
    editor::TextBuffer,
    text,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod quote_callout_tests;

#[cfg(test)]
mod atomic_edit_tests;

#[cfg(test)]
mod block_split_tests;

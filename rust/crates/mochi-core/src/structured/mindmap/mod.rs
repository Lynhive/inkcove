//! 完整保留扩展 XML 节点的 FreeMind/Freeplane `.mm` 思维导图文档读写。

mod operations;
mod xml;

pub use operations::NodePosition;
pub use xml::{parse, serialize, template, Content, Element, MindMapDocument};

#[cfg(test)]
mod tests;

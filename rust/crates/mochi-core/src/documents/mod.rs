//! 笔记解析、块级增删改、OCR、外部导入导出、模板与字数统计。

#[allow(unused_imports)]
pub(super) use crate::*;

pub mod analytics;
pub mod document_backup;
pub mod document_blocks;
pub mod document_format;
pub mod document_insert;
pub mod document_range;
pub mod document_unread;
pub mod exam;
pub mod exports;
pub mod external_import;
pub mod image_ocr;
pub mod markdown_mindmap;
pub mod markdown_scan;
pub mod note_parser;
pub mod office;
pub mod sub_documents;
pub mod table_style;
pub mod templates;
pub mod word_count;

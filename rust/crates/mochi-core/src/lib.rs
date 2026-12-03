//! Inkcove 核心跨平台业务引擎。
//!
//! 目录按八大领域分层组织：
//! - [`foundation`]：路径、原子写盘、颜色、时间、URL 与基础文本算法；
//! - [`config`]：设置描述表、发行版信息与扩展包元数据；
//! - [`storage`]：工作区文件系统、Git 时光机、监听对账与 AppData 同步；
//! - [`documents`]：笔记解析、块编辑、OCR、外部导入导出与模板；
//! - [`structured`]：多维表格 Base、画布、导图、元数据索引与全文检索；
//! - [`ai_engine`]：墨池 AI 引擎、MCP 服务与长期记忆；
//! - [`extensions`]：插件契约、市场、网页剪藏与快捷导航；
//! - [`optional_domains`]：日程、伙伴、桌面卡片、自动化、工作流与脚本等可选扩展域。

pub use mochi_i18n;

pub mod ai_engine;
pub mod config;
pub mod documents;
pub mod extensions;
pub mod first_workspace_manual;
pub mod foundation;
pub mod markdown_lite;
pub mod optional_domains;
pub mod storage;
pub mod structured;

#[cfg(test)]
pub(crate) mod test_support;

pub use ai_engine::{ai, console_system, mcp_server, memory};
pub use config::{
    app_settings, distribution, official_packs, product_knowledge, settings, updates,
};
pub use documents::{
    analytics, document_backup, document_blocks, document_format, document_insert, document_range,
    document_unread, exam, exports, external_import, image_ocr, markdown_mindmap, markdown_scan,
    note_parser, office, sub_documents, table_style, templates, word_count,
};
pub use extensions::{capture, marketplace, plugin_when, plugins, quick_navigation, web_clipper};
pub use foundation::{
    color, fs_atomic, json2, jstime, mochi_url, object_reference, paths, text_diff, text_util,
};
pub use optional_domains::{
    agenda, base_automation, desktop_cards, peers, script, script_security, workflows,
};
pub use storage::{
    domain, favorites, files, git, link_files, mapped_folders, recovery, rename, rename_links,
    shell, sidecars, sync_appdata, time_machine, transfer, watcher, workspace,
};
pub use structured::{
    base, base_export, base_reference_paths, base_templates, canvas, folder_base, metadata_index,
    mindmap, search,
};

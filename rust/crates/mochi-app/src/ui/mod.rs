//! UI 生成布局和绘制指令，不持有 Win32 资源。
//!
//! 阶段 2：macOS 只编译文档区（render 管线）需要的模块闭包；chrome/编辑/首页等
//! 仍保留在磁盘上（`#[cfg(windows)]`，待阶段 3 接回）。单一代码根不变。

#[cfg(windows)]
pub mod agenda;
pub mod tree_row;
#[cfg(windows)]
pub mod agent_config;
pub mod ai_embeds;
#[cfg(windows)]
pub mod ai_images;
pub mod ai_markdown;
#[cfg(windows)]
pub mod ai_memory;
#[cfg(windows)]
pub mod ai_scroll;
#[cfg(windows)]
pub mod ai_workspace;
#[cfg(windows)]
pub mod assistant;
pub mod background;
#[cfg(windows)]
pub mod backlinks;
#[cfg(windows)]
pub mod base_view;
pub mod block_markers;
#[cfg(windows)]
pub mod canvas_view;
#[cfg(windows)]
pub mod capture_view;
pub mod chrome;
#[cfg(windows)]
pub mod cloud_sync;
pub mod code_blocks;
pub mod command;
#[cfg(windows)]
pub mod command_review;
pub mod comment_anchors;
pub mod containers;
#[cfg(windows)]
pub mod context_menu_preferences;
#[cfg(windows)]
#[cfg(test)]
mod customization_tests;
#[cfg(windows)]
pub mod desktop_cards;
#[cfg(windows)]
pub mod diff_view;
pub mod doc_lens;
pub mod document;
pub mod document_progress;
pub mod draw;
pub mod editor;
pub mod editor_images;
pub mod editor_preferences;
#[cfg(windows)]
pub mod exam_view;
#[cfg(windows)]
pub mod export_dialog;
pub mod file_title;
#[cfg(windows)]
pub mod findbar;
pub mod format;
pub mod generative_ui;
pub mod guides;
pub mod heading_colors;
pub mod highlight;
pub mod home;
pub mod icons;
pub mod imginfo;
#[cfg(windows)]
pub mod import_picker;
#[cfg(windows)]
pub mod inline_diff;
#[cfg(windows)]
pub mod input_feedback;
pub mod interaction;
pub mod interactive;
pub mod large_document;
#[cfg(windows)]
pub mod latex_paste;
pub mod layout;
pub mod live;
#[cfg(windows)]
pub mod mapped_folder;
#[cfg(windows)]
pub mod marketplace;
pub mod math_editor;
pub mod math_layout;
pub mod math_runs;
pub mod math_wrap;
pub mod mathtext;
pub mod measurement;
pub mod mermaid;
pub mod mindmap_view;
pub mod navigation;
pub mod navigation_preferences;
pub mod notebook;
#[cfg(windows)]
pub mod notifications;
pub mod object_link;
#[cfg(windows)]
pub mod object_picker;
pub mod outline;
pub mod overlay_scrollbar;
#[cfg(windows)]
pub mod panels;
#[cfg(windows)]
pub mod paste;
#[cfg(windows)]
pub mod pdf_annotations;
#[cfg(windows)]
pub mod peers;
#[cfg(windows)]
pub mod pinyin;
#[cfg(windows)]
pub mod plugin_view;
pub mod popup_menu;
pub mod properties_header;
#[cfg(windows)]
pub mod providers;
#[cfg(windows)]
pub mod qr;
#[cfg(windows)]
pub mod quick_navigation;
pub mod rich;
#[cfg(windows)]
pub mod search;
#[cfg(windows)]
pub mod settings;
pub mod settings_values;
#[cfg(windows)]
pub mod sheet_view;
#[cfg(windows)]
pub mod shortcuts;
pub mod sidebar;
pub mod status_bar;
pub mod styles;
#[cfg(windows)]
pub mod surface_bridge;
pub mod surfaces;
pub mod tab_bar;
#[cfg(windows)]
pub mod table_borders_popup;
pub mod table_edit;
#[cfg(windows)]
pub mod table_picker;
#[cfg(windows)]
pub mod template_picker;
#[cfg(windows)]
pub mod templates;
pub mod text;
pub mod theme;
#[cfg(windows)]
pub mod time_machine_diff;
pub mod toast;
#[cfg(windows)]
pub mod toast_details;
#[cfg(windows)]
pub mod today_schedule;
pub mod toolbar;
#[cfg(windows)]
pub mod tree_preferences;
#[cfg(windows)]
#[cfg(debug_assertions)]
pub mod ux_feedback_preview;
#[cfg(windows)]
pub mod viewer;
#[cfg(windows)]
pub mod views;
pub mod welcome;
pub mod widgets;
#[cfg(windows)]
pub mod workflows;
pub mod workspace_graph;
pub mod workspace_ui;
pub mod zoom;

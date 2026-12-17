//! C-007：三态（欢迎 / Home / 编辑器）与每标签状态。
//!
//! 每个打开的文档 tab 独占：`TextBuffer`（全文 + 选区 + undo）、`view::DocPane`
//! （排版缓存）、文稿滚动、三视图（lens / slides / mindmap）、查找状态与盘上快照。
//! 原来 `Runtime` 上全局一份的 `lens / slides / … / find` 都搬到了这里。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::platform_macos::state::Document;
use crate::platform_macos::text_input::FindState;
use crate::ui::doc_lens::DocLens;
use crate::ui::editor::TextBuffer;
use crate::view::DocPane;

/// C-008：独立页中的整页（命令面板是 overlay，不在这里；插件市场 2026-12-16 按用户要求关闭）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageKind {
    Settings,
    Templates,
    Schedule,
    Inbox,
    Favorites,
    Recent,
    Graph,
}

impl PageKind {
    pub const ALL: [PageKind; 7] = [
        PageKind::Settings,
        PageKind::Templates,
        PageKind::Schedule,
        PageKind::Inbox,
        PageKind::Favorites,
        PageKind::Recent,
        PageKind::Graph,
    ];

    pub fn id(self) -> &'static str {
        match self {
            PageKind::Settings => "settings",
            PageKind::Templates => "templates",
            PageKind::Schedule => "schedule",
            PageKind::Inbox => "inbox",
            PageKind::Favorites => "favorites",
            PageKind::Recent => "recent",
            PageKind::Graph => "graph",
        }
    }

    pub fn title(self) -> String {
        let key = match self {
            PageKind::Settings => "ui.common.settings",
            PageKind::Templates => "ui.navigation.item.templates",
            PageKind::Schedule => "ui.navigation.item.schedule",
            PageKind::Inbox => "ui.navigation.item.inbox",
            PageKind::Favorites => "ui.navigation.item.favorites",
            PageKind::Recent => "ui.navigation.item.recent",
            PageKind::Graph => "ui.navigation.item.graph",
        };
        mochi_i18n::text(key).to_owned()
    }

    /// 对应 chrome 的 `WorkspaceView`（只影响外壳：隐藏侧栏 / 标签条 / 状态栏等）。
    pub fn workspace_view(self) -> crate::ui::chrome::WorkspaceView {
        use crate::ui::chrome::WorkspaceView;
        match self {
            PageKind::Templates => WorkspaceView::Templates,
            PageKind::Schedule => WorkspaceView::Schedule,
            PageKind::Inbox => WorkspaceView::Inbox,
            PageKind::Favorites => WorkspaceView::Home,
            PageKind::Recent => WorkspaceView::Recent,
            PageKind::Graph => WorkspaceView::Graph,
            PageKind::Settings => WorkspaceView::Home,
        }
    }
}

/// macOS 壳的主画面（C-007 三态 + C-008 独立页）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainView {
    Welcome,
    Home,
    Editor,
    Page(PageKind),
}

/// 一个已打开文档 tab 的全部状态。
pub struct TabState {
    pub path: PathBuf,
    /// 规范化路径（单路径锁用；canonicalize 失败时退回词法路径）。
    pub canonical: PathBuf,
    /// 编辑正文（#22 的唯一真理源；保存前脏标记相对上次写盘）。
    pub buffer: TextBuffer,
    /// `view::DocPane` 排版缓存（文稿编辑用）。
    pub pane: DocPane,
    /// `ui::document` 的解析 / 排版快照：查找、导图 / 演示、内嵌块沿用这条旧管线。
    pub document: Document,
    /// 文稿（DocPane）滚动偏移。
    pub scroll: f32,
    pub lens: DocLens,
    pub find: FindState,
    pub slides: Vec<mochi_core::markdown_mindmap::MarkdownSlide>,
    pub slide_index: usize,
    pub slide_scroll: f32,
    pub slide_docs: HashMap<usize, Document>,
    /// C-009 #37：演示的代码行聚光灯、激光笔、宣纸白主题（每 tab 独立）。
    pub spotlight_enabled: bool,
    pub spotlight_target: Option<(usize, usize)>,
    pub laser_enabled: bool,
    pub laser_trail: Vec<(f32, f32, std::time::Instant)>,
    pub presentation_theme: crate::ui::doc_lens::PresentationTheme,
    pub mindmap: Option<crate::ui::mindmap_view::State>,
    /// 最近一次读/写盘后的盘上全文（外部变化轮询的基线）。
    pub disk_text: String,
    /// 与磁盘冲突：盘上内容被外部改过、而 buffer 有本地改动（不覆盖任何一方）。
    pub conflict: bool,
    /// C-009 #42：最近一次冲突处置失败的可见说明；成功后清掉。
    pub conflict_error: Option<String>,
    /// 保存 in-flight（防重入标志）。
    pub saving: bool,
}

impl TabState {
    pub fn open(backend: &crate::render::backend::Backend, path: &Path, width: f32) -> anyhow::Result<Self> {
        let source = std::fs::read_to_string(path)
            .map_err(|error| anyhow::anyhow!("读取文档失败：{}: {error}", path.display()))?;
        Ok(Self::from_source(backend, path, source, width))
    }

    pub fn from_source(
        backend: &crate::render::backend::Backend,
        path: &Path,
        source: String,
        width: f32,
    ) -> Self {
        let buffer = TextBuffer::new(source.clone());
        let document = Document::from_source(backend, path, source.clone(), width);
        let mut pane = DocPane::default();
        pane.set_base_dir(path.parent());
        pane.set_code_document(path);
        Self {
            path: path.to_path_buf(),
            canonical: canonical_key(path),
            buffer,
            pane,
            document,
            scroll: 0.0,
            lens: DocLens::Manuscript,
            find: FindState::default(),
            slides: Vec::new(),
            slide_index: 0,
            slide_scroll: 0.0,
            slide_docs: HashMap::new(),
            spotlight_enabled: false,
            spotlight_target: None,
            laser_enabled: false,
            laser_trail: Vec::new(),
            presentation_theme: crate::ui::doc_lens::PresentationTheme::Auto,
            mindmap: None,
            disk_text: source,
            conflict: false,
            conflict_error: None,
            saving: false,
        }
    }

    pub fn title(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_owned())
    }

    /// 用 buffer 当前文本重建 `Document` 快照（保存后 / 打开内嵌源码对话框前）。
    /// 不改变 scroll / slides；调用方按需清理。
    pub fn sync_document_from_buffer(&mut self, backend: &crate::render::backend::Backend) {
        if self.document.source == self.buffer.text() {
            return;
        }
        let width = self.document.layout_width.max(1.0);
        let mut doc = Document::from_source(backend, &self.path, self.buffer.text().to_owned(), width);
        doc.viewport_height_hint = self.document.viewport_height_hint;
        doc.scroll = self.document.scroll.min(doc.max_scroll(doc.viewport_height_hint));
        self.document = doc;
    }

    pub fn is_dirty(&self) -> bool {
        self.buffer.dirty()
    }
}

/// 规范化路径作单路径锁的键；canonicalize 失败时退回到词法清理（不 panic）。
pub fn canonical_key(path: &Path) -> PathBuf {
    match path.canonicalize() {
        Ok(p) => p,
        Err(_) => {
            let mut out = PathBuf::new();
            for part in path.components() {
                use std::path::Component;
                match part {
                    Component::CurDir => {}
                    Component::ParentDir => {
                        out.pop();
                    }
                    other => out.push(other.as_os_str()),
                }
            }
            out
        }
    }
}

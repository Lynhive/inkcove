//! 小记复用普通文档标签，此模块只确保小记文件存在。

use crate::ui::interaction::{HitList, ScrollState};
use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone};
use mochi_core::domain::FileNode;

use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::text::{self, Emphasis};
use super::theme::{self, Palette};
use super::widgets::{FieldLook, TextField};

/// 标题区域随 Display 字号扩展，默认仍为 36px 标题 + 20px 留白。
fn header_height() -> f32 {
    TextStyle::Display.line_height().max(36.0) + 20.0
}

/// `formatCapturedAt` / `formatModifiedTime`：相对时间。
pub fn relative_time(ms: i64, now_ms: i64) -> String {
    let diff = now_ms - ms;
    if diff < 60_000 {
        return mochi_i18n::text("ui.views.time.just_now").into();
    }
    if diff < 3_600_000 {
        return mochi_i18n::message(
            "ui.views.time.minutes_ago",
            &[("count", (diff / 60_000).to_string())],
        );
    }
    if diff < 86_400_000 {
        return mochi_i18n::message(
            "ui.views.time.hours_ago",
            &[("count", (diff / 3_600_000).to_string())],
        );
    }
    if diff < 7 * 86_400_000 {
        return mochi_i18n::message(
            "ui.views.time.days_ago",
            &[("count", (diff / 86_400_000).to_string())],
        );
    }
    match (
        Local.timestamp_millis_opt(ms).single(),
        Local.timestamp_millis_opt(now_ms).single(),
    ) {
        (Some(t), Some(now)) => {
            if chrono::Datelike::year(&t) == chrono::Datelike::year(&now) {
                t.format("%m/%d %H:%M").to_string()
            } else {
                t.format("%Y/%m/%d %H:%M").to_string()
            }
        }
        _ => mochi_i18n::text("ui.views.time.unknown").into(),
    }
}

/// 头部的绘制，两个视图共用。返回内容区起点 y。
fn paint_header(list: &mut DrawList, col: Rect, title: &str, p: &Palette) -> f32 {
    let y = col.top;
    let title_height = TextStyle::Display.line_height().max(36.0);
    list.text_run(
        Rect::new(col.left, y, col.right, y + title_height),
        title,
        TextStyle::Display,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    y + header_height()
}

/// 内容列：`mx-auto max-w-[N] px-6`。
fn column(area: Rect, max_w: f32) -> Rect {
    let w = (area.width() - 48.0).min(max_w);
    let left = ((area.left + area.right) / 2.0 - w / 2.0).round();
    Rect::new(left, area.top + 24.0, left + w, area.bottom)
}

pub(crate) fn clean_display_posix_path(raw: &str) -> String {
    let replaced = mochi_core::paths::to_forward_slashes(raw);
    let stripped = if replaced
        .get(..8)
        .is_some_and(|head| head.eq_ignore_ascii_case("//?/unc/"))
    {
        format!("//{}", &replaced[8..])
    } else if let Some(rest) = replaced.strip_prefix("//?/") {
        rest.to_owned()
    } else {
        replaced
    };
    stripped.trim_end_matches('/').to_owned()
}

pub(crate) fn display_relative_parent(path: &Path, workspace: &Path) -> String {
    let Some(parent_path) = path.parent() else {
        return String::new();
    };
    let parent = clean_display_posix_path(&parent_path.to_string_lossy());
    let root = clean_display_posix_path(&workspace.to_string_lossy());
    if parent.is_empty() || root.is_empty() {
        return parent;
    }
    if parent.starts_with("//") != root.starts_with("//")
        || parent.starts_with('/') != root.starts_with('/')
    {
        return parent;
    }
    let parent_parts: Vec<&str> = parent.split('/').filter(|s| !s.is_empty()).collect();
    let root_parts: Vec<&str> = root.split('/').filter(|s| !s.is_empty()).collect();
    if !root_parts.is_empty()
        && root_parts.len() <= parent_parts.len()
        && root_parts
            .iter()
            .zip(&parent_parts)
            .all(|(a, b)| a.to_lowercase() == b.to_lowercase())
    {
        parent_parts[root_parts.len()..].join("/")
    } else {
        parent
    }
}

// =====================================================================
// 收件箱
// =====================================================================

pub mod inbox;

// =====================================================================
// 最近
// =====================================================================

pub mod recent {
    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    pub struct Doc {
        pub path: PathBuf,
        pub name: String,
        pub title: String,
        pub parent: String,
        pub library: Option<String>,
        pub mtime_ms: i64,
        pub size: u64,
        pub type_label: &'static str,
    }

    pub struct State {
        pub docs: Vec<Doc>,
        pub query: TextField,
        pub scroll: f32,
        pub loaded: bool,
        pub error: String,
    }

    impl Default for State {
        fn default() -> Self {
            let mut query = TextField::localized("ui.views.recent.query_placeholder");
            query.style = TextStyle::Label;
            State {
                docs: Vec::new(),
                query,
                scroll: 0.0,
                loaded: false,
                error: String::new(),
            }
        }
    }

    impl State {
        pub fn filtered(&self) -> Vec<&Doc> {
            let q = self.query.text().trim().to_lowercase();
            if q.is_empty() {
                return self.docs.iter().collect();
            }
            self.docs
                .iter()
                .filter(|d| {
                    d.title.to_lowercase().contains(&q)
                        || d.name.to_lowercase().contains(&q)
                        || mochi_core::paths::forward_slash_path(&d.path)
                            .to_lowercase()
                            .contains(&q)
                        || d.library
                            .as_deref()
                            .map(|l| l.to_lowercase().contains(&q))
                            .unwrap_or(false)
                })
                .collect()
        }
    }

    /// `detectFileType` 的文档类别 + `getFileTypeInfo().description`。
    pub fn type_label(name: &str) -> Option<&'static str> {
        let ext = name
            .rsplit_once('.')
            .map(|(_, e)| e.to_lowercase())
            .unwrap_or_default();
        Some(match ext.as_str() {
            "md" | "mc" | "mdx" | "markdown" => mochi_i18n::text("ui.views.file_type.markdown"),
            "mm" => mochi_i18n::text("ui.views.file_type.mind_map"),
            "txt" => mochi_i18n::text("ui.views.file_type.plain_text"),
            "pdf" => mochi_i18n::text("ui.views.file_type.pdf"),
            "doc" | "docx" => mochi_i18n::text("ui.views.file_type.word_document"),
            "html" | "htm" => mochi_i18n::text("ui.views.file_type.html_page"),
            _ if name.ends_with(".link.json") => mochi_i18n::text("ui.views.file_type.link"),
            _ => return None,
        })
    }

    /// `formatFileSize`。
    pub fn format_size(bytes: u64) -> String {
        if bytes < 1024 {
            format!("{bytes} B")
        } else if bytes < 1024 * 1024 {
            format!("{:.1} KB", bytes as f64 / 1024.0)
        } else {
            format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
        }
    }

    /// 只收集属于可见知识库的文档并按修改时间倒序。
    pub fn collect(
        nodes: &[FileNode],
        workspace: &Path,
        libraries: &[(String, PathBuf)],
    ) -> Vec<Doc> {
        fn walk(
            nodes: &[FileNode],
            workspace: &Path,
            libraries: &[(String, PathBuf)],
            out: &mut Vec<Doc>,
        ) {
            for n in nodes {
                if let Some(children) = &n.children {
                    walk(children, workspace, libraries, out);
                }
                if n.is_directory() {
                    continue;
                }
                let Some(type_label) = type_label(&n.name) else {
                    continue;
                };
                let path = PathBuf::from(&n.path);
                let norm = clean_display_posix_path(&n.path).to_lowercase();
                let library = libraries
                    .iter()
                    .find(|(_, lp)| {
                        let lp = clean_display_posix_path(&lp.to_string_lossy()).to_lowercase();
                        norm == lp || norm.starts_with(&format!("{lp}/"))
                    })
                    .map(|(name, _)| name.clone());
                // 库名缺失意味着该文档不在知识库目录树中（例如内置 Agent Skills）。
                if library.is_none() {
                    continue;
                }
                let parent = display_relative_parent(&path, workspace);
                let title = match n.name.rfind('.') {
                    Some(i) if i > 0 => n.name[..i].to_owned(),
                    _ => n.name.clone(),
                };
                out.push(Doc {
                    path,
                    name: n.name.clone(),
                    title,
                    parent,
                    library,
                    mtime_ms: n
                        .mtime
                        .as_deref()
                        .and_then(mochi_core::jstime::try_parse_millis)
                        .unwrap_or(0),
                    size: n.size.unwrap_or(0).max(0) as u64,
                    type_label,
                });
            }
        }
        let mut out = Vec::new();
        walk(nodes, workspace, libraries, &mut out);
        out.sort_by_key(|b| std::cmp::Reverse(b.mtime_ms));
        out
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Hit {
        Refresh,
        Query,
        Doc(usize),
        Blank,
    }

    #[derive(Debug, Clone, Default)]
    pub struct Layout {
        pub entries: Vec<(Rect, Hit)>,
        pub card: Rect,
        pub content_height: f32,
        pub viewport: Rect,
    }

    impl Layout {
        pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
            if let Some((_, h)) = HitList::new(&self.entries).last_at(x, y) {
                return Some(*h);
            }
            self.viewport.contains(x, y).then_some(Hit::Blank)
        }
        pub fn rect_of(&self, h: Hit) -> Option<Rect> {
            HitList::new(&self.entries).first_rect(&h)
        }
        pub fn max_scroll(&self) -> f32 {
            ScrollState::new(self.content_height, self.viewport.height()).max_offset()
        }
    }

    const ROW_H: f32 = 12.0 + 36.0 + 12.0;

    pub fn layout(s: &State, area: Rect) -> Layout {
        let mut out = Layout::default();
        if area.is_empty() {
            return out;
        }
        out.viewport = area;
        let col = column(area, 1120.0);
        let top = col.top - s.scroll;
        let ref_w = 16.0
            + 8.0
            + text::measure(mochi_i18n::text("ui.views.refresh"), TextStyle::Label)
            + 24.0;
        out.entries.push((
            Rect::new(
                col.right - ref_w,
                top + header_height() - 20.0 - 36.0,
                col.right,
                top + header_height() - 20.0,
            ),
            Hit::Refresh,
        ));
        let mut y = top + header_height();
        out.entries
            .push((Rect::new(col.left, y, col.right, y + 40.0), Hit::Query));
        y += 40.0 + 16.0;
        let card_top = y;
        y += 44.0 + 1.0; // 卡片头「文档记录」
        let docs = s.filtered();
        if docs.is_empty() {
            y += 60.0;
        }
        for i in 0..docs.len() {
            out.entries
                .push((Rect::new(col.left, y, col.right, y + ROW_H), Hit::Doc(i)));
            y += ROW_H + 1.0;
        }
        out.card = Rect::new(col.left, card_top, col.right, y);
        out.content_height = y + s.scroll - area.top + 24.0;
        out.entries.retain(|(r, h)| match h {
            Hit::Doc(_) => r.bottom > area.top && r.top < area.bottom,
            _ => true,
        });
        out
    }

    pub fn paint(
        list: &mut DrawList,
        area: Rect,
        s: &mut State,
        lay: &Layout,
        focused: bool,
        now_ms: i64,
        p: &Palette,
    ) {
        if area.is_empty() {
            return;
        }
        list.push_clip(area);
        list.rect(area, p.area_main_default);
        let col = column(area, 1120.0);
        let top = col.top - s.scroll;
        paint_header(
            list,
            Rect::new(col.left, top, col.right, col.bottom),
            mochi_i18n::text("ui.views.recent.title"),
            p,
        );
        if let Some(r) = lay.rect_of(Hit::Refresh) {
            list.rounded_rect(r, 6.0, p.surface);
            list.rounded_border(r, 6.0, p.border);
            list.icon_centered(
                Rect::new(r.left + 12.0, r.top, r.left + 28.0, r.bottom),
                Icon::REFRESH_CW,
                16.0,
                p.muted,
            );
            list.text(
                Rect::new(r.left + 36.0, r.top, r.right, r.bottom),
                mochi_i18n::text("ui.views.refresh"),
                TextStyle::Label,
                p.muted,
            );
        }
        if let Some(r) = lay.rect_of(Hit::Query) {
            list.rounded_rect(r, 8.0, p.surface);
            list.rounded_border(r, 8.0, if focused { p.accent } else { p.border });
            list.icon_centered(
                Rect::new(r.left + 12.0, r.top, r.left + 28.0, r.bottom),
                Icon::SEARCH,
                16.0,
                p.muted,
            );
            s.query.paint(
                list,
                Rect::new(r.left + 40.0, r.top, r.right - 12.0, r.bottom),
                focused,
                p,
                FieldLook::bare(),
            );
        }
        let card = lay.card;
        list.rounded_rect(card, 8.0, p.surface);
        list.rounded_border(card, 8.0, p.border);
        let docs = s.filtered();
        list.text_run(
            Rect::new(
                card.left + 16.0,
                card.top,
                card.right - 16.0,
                card.top + 44.0,
            ),
            mochi_i18n::text("ui.views.recent.documents"),
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            Emphasis::Bold,
        );
        list.text_aligned(
            Rect::new(
                card.left + 16.0,
                card.top,
                card.right - 16.0,
                card.top + 44.0,
            ),
            mochi_i18n::message(
                "ui.views.recent.document_count",
                &[("count", docs.len().to_string())],
            ),
            TextStyle::Caption,
            p.muted,
            Align::Trailing,
        );
        list.hline(card.left + 1.0, card.right - 1.0, card.top + 44.0, p.border);
        if !s.error.is_empty() {
            list.text(
                Rect::new(
                    card.left + 16.0,
                    card.top + 45.0,
                    card.right - 16.0,
                    card.top + 105.0,
                ),
                s.error.clone(),
                TextStyle::Label,
                0xEF4444,
            );
        } else if docs.is_empty() {
            let msg = if s.query.text().trim().is_empty() {
                mochi_i18n::text("ui.views.recent.empty")
            } else {
                mochi_i18n::text("ui.views.recent.no_match")
            };
            list.text(
                Rect::new(
                    card.left + 16.0,
                    card.top + 45.0,
                    card.right - 16.0,
                    card.top + 105.0,
                ),
                msg,
                TextStyle::Label,
                p.muted,
            );
        }
        for (r, h) in &lay.entries {
            let Hit::Doc(i) = h else { continue };
            let d = docs[*i];
            if *i > 0 {
                list.hline(card.left + 1.0, card.right - 1.0, r.top - 1.0, p.border);
            }
            let icon_box = Rect::new(r.left + 16.0, r.top + 12.0, r.left + 52.0, r.top + 48.0);
            list.rounded_rect(icon_box, 6.0, theme::mix(p.accent, p.surface, 0.10));
            list.icon_centered(icon_box, Icon::FILE_TEXT, 16.0, p.accent);
            let text_left = r.left + 64.0;
            let right_w = 160.0;
            let text_right = r.right - 16.0 - right_w;
            list.text_run(
                Rect::new(text_left, r.top + 10.0, text_right, r.top + 30.0),
                text::ellipsize(&d.title, TextStyle::Label, text_right - text_left),
                TextStyle::Label,
                p.foreground,
                Align::Leading,
                Emphasis::Bold,
            );
            let mut sub = String::new();
            if let Some(lib) = &d.library {
                sub.push_str(lib);
                if !d.parent.is_empty() {
                    sub.push_str(" · ");
                }
            }
            sub.push_str(&d.parent);
            list.icon_centered(
                Rect::new(text_left, r.top + 32.0, text_left + 14.0, r.top + 48.0),
                Icon::FOLDER_OPEN,
                14.0,
                p.muted,
            );
            list.text(
                Rect::new(text_left + 18.0, r.top + 32.0, text_right, r.top + 48.0),
                text::ellipsize(&sub, TextStyle::Caption, text_right - text_left - 18.0),
                TextStyle::Caption,
                p.muted,
            );
            // 右侧：时间 + 类型/大小
            list.text_aligned(
                Rect::new(text_right, r.top + 10.0, r.right - 16.0, r.top + 30.0),
                relative_time(d.mtime_ms, now_ms),
                TextStyle::Label,
                p.foreground,
                Align::Trailing,
            );
            list.text_aligned(
                Rect::new(text_right, r.top + 32.0, r.right - 16.0, r.top + 48.0),
                format!("{} · {}", d.type_label, format_size(d.size)),
                TextStyle::Caption,
                p.muted,
                Align::Trailing,
            );
        }
        list.pop_clip();
    }
}

// =====================================================================
// 收藏
// =====================================================================

/// 收藏摘要与最近视图共用文档资料结构，但数据来源独立：收藏路径可能指向图片、
/// 表格或多维表格，而 `recent::collect` 只收集少数笔记类型。
pub mod favorites {
    use super::recent;
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::time::UNIX_EPOCH;

    #[derive(Default)]
    pub struct State {
        pub docs: Vec<recent::Doc>,
        pub loaded: bool,
        pub error: String,
    }

    /// `open_file` 可交给文本编辑器或文件查看器处理的文件，都允许出现在收藏里。
    /// 未知后缀也保留为「文件」：查看器会给出自己的不支持提示，收藏页不应丢掉用户
    /// 明确收藏的路径。
    pub fn type_label(name: &str) -> &'static str {
        let lower = name.to_lowercase();
        if lower.ends_with(".link.json") {
            return mochi_i18n::text("ui.views.file_type.link");
        }
        match lower.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("") {
            "mcb" => mochi_i18n::text("ui.views.file_type.multidimensional_table"),
            "mm" => mochi_i18n::text("ui.views.file_type.mind_map"),
            "exam" => mochi_i18n::text("ui.views.file_type.exercise"),
            "md" | "markdown" | "mc" | "mdx" => mochi_i18n::text("ui.views.file_type.markdown"),
            "txt" => mochi_i18n::text("ui.views.file_type.plain_text"),
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" | "bmp" | "ico" => {
                mochi_i18n::text("ui.views.file_type.image")
            }
            "pdf" => mochi_i18n::text("ui.views.file_type.pdf"),
            "doc" | "docx" => mochi_i18n::text("ui.views.file_type.word_document"),
            "xls" | "xlsx" => mochi_i18n::text("ui.views.file_type.spreadsheet"),
            "ppt" | "pptx" => mochi_i18n::text("ui.views.file_type.presentation"),
            "html" | "htm" => mochi_i18n::text("ui.views.file_type.html_page"),
            "js" | "jsx" | "ts" | "tsx" | "py" | "rb" | "java" | "c" | "cpp" | "cs" | "go"
            | "rs" | "php" | "css" | "scss" | "json" | "xml" | "yaml" | "yml" | "sh" | "bash"
            | "sql" | "swift" | "kt" | "r" => mochi_i18n::text("ui.views.file_type.code_file"),
            _ => mochi_i18n::text("ui.views.file_type.file"),
        }
    }

    fn normalized(path: &Path) -> String {
        super::clean_display_posix_path(&path.to_string_lossy()).to_lowercase()
    }

    fn resolved(path: &Path, workspace: &Path) -> PathBuf {
        // `Path::is_absolute` 使用当前宿主系统的路径规则。测试和导入的数据中
        // 可能包含 Windows 盘符路径，即使代码正在另一种操作系统上运行。
        let cleaned = super::clean_display_posix_path(&path.to_string_lossy());
        let windows_absolute = cleaned.len() >= 3
            && cleaned.as_bytes().get(1) == Some(&b':')
            && cleaned.as_bytes().get(2) == Some(&b'/');
        if path.is_absolute() || windows_absolute || cleaned.starts_with("//") {
            path.to_path_buf()
        } else {
            workspace.join(path)
        }
    }

    fn relative_parent(path: &Path, workspace: &Path) -> String {
        super::display_relative_parent(path, workspace)
    }

    fn modified_ms(metadata: &std::fs::Metadata) -> i64 {
        metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .and_then(|duration| i64::try_from(duration.as_millis()).ok())
            .unwrap_or(0)
    }

    /// 从持久化收藏路径读取当前仍存在的文件。
    ///
    /// 这里故意不回写收藏存储：文件暂时不存在时只隐藏这一行，等用户修复路径
    /// 或外部同步完成后仍可再次显示。返回值沿用最近页的 `Doc`，便于打开逻辑复用。
    pub fn collect(
        paths: &[PathBuf],
        workspace: &Path,
        libraries: &[(String, PathBuf)],
    ) -> Vec<recent::Doc> {
        let mut seen = HashSet::new();
        let mut docs = Vec::new();
        for path in paths {
            let path = resolved(path, workspace);
            if !seen.insert(normalized(&path)) {
                continue;
            }
            let Ok(metadata) = std::fs::metadata(&path) else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            let title = match name.rfind('.') {
                Some(index) if index > 0 => name[..index].to_owned(),
                _ => name.clone(),
            };
            let path_key = normalized(&path);
            let library = libraries
                .iter()
                .find(|(_, library_path)| {
                    let library_key = normalized(library_path);
                    path_key == library_key || path_key.starts_with(&format!("{library_key}/"))
                })
                .map(|(name, _)| name.clone());
            docs.push(recent::Doc {
                parent: relative_parent(&path, workspace),
                name: name.clone(),
                title,
                library,
                mtime_ms: modified_ms(&metadata),
                size: metadata.len(),
                type_label: type_label(&name),
                path,
            });
        }
        docs.sort_by(|a, b| {
            b.mtime_ms
                .cmp(&a.mtime_ms)
                .then_with(|| a.path.cmp(&b.path))
        });
        docs
    }
}

// =====================================================================
// 小记
// =====================================================================

pub mod quick_note {
    use super::*;
    use std::io::Write;

    /// 复用已有小记；首次创建时使用用户选择的新笔记格式。
    pub fn ensure(workspace: &Path) -> std::io::Result<PathBuf> {
        ensure_with_extension(workspace, crate::ui::sidebar::default_document_extension())
    }

    pub fn ensure_with_extension(workspace: &Path, extension: &str) -> std::io::Result<PathBuf> {
        let markdown = workspace.join("小记.md");
        // 带富文本标记的保存可能把 Markdown 升级为 `.mc`。优先保留仍在
        // 工作区中的 Markdown；只有它不存在时才复用编译格式，避免再次
        // 进小记时凭空创建一份空的 `小记.md`。
        if markdown.is_file() {
            return Ok(markdown);
        }
        let compiled = workspace.join("小记.mc");
        if compiled.is_file() {
            return Ok(compiled);
        }

        let preferred = if extension == ".mc" {
            &compiled
        } else {
            &markdown
        };

        // 调用 `exists` 后直接 `write`，并发创建时可能会截断另一实例刚写入的内容。
        // create_new 把「创建」变成一次原子操作；撞到并发创建者时复用其文件。
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(preferred)
        {
            Ok(mut file) => {
                file.write_all("# 小记\n\n".as_bytes())?;
                file.flush()?;
                Ok(preferred.clone())
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if markdown.is_file() {
                    Ok(markdown)
                } else if compiled.is_file() {
                    Ok(compiled)
                } else {
                    Err(error)
                }
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::draw::DrawCmd;

    const AREA: Rect = Rect {
        left: 220.0,
        top: 32.0,
        right: 1200.0,
        bottom: 800.0,
    };

    fn texts(list: &DrawList) -> Vec<String> {
        list.cmds()
            .iter()
            .filter_map(|c| match c {
                DrawCmd::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn relative_time_matches_the_electron_thresholds() {
        let now = 1_756_800_000_000;
        assert_eq!(relative_time(now - 30_000, now), "刚刚");
        assert_eq!(relative_time(now - 5 * 60_000, now), "5 分钟前");
        assert_eq!(relative_time(now - 3 * 3_600_000, now), "3 小时前");
        assert_eq!(relative_time(now - 2 * 86_400_000, now), "2 天前");
        assert!(relative_time(now - 30 * 86_400_000, now).contains('/'));
    }

    fn node(name: &str, path: &str, dir: bool, mtime: &str, children: Vec<FileNode>) -> FileNode {
        FileNode {
            id: path.into(),
            name: name.into(),
            path: path.into(),
            kind: if dir {
                "directory".into()
            } else {
                "file".into()
            },
            children: dir.then_some(children),
            mtime: (!dir).then(|| mtime.to_owned()),
            size: (!dir).then_some(2048),
            ..Default::default()
        }
    }

    #[test]
    fn recent_collects_documents_newest_first_and_labels_their_library() {
        let ws = Path::new("D:/ws");
        let libs = vec![(
            "计算机通识".to_owned(),
            PathBuf::from("D:/ws/知识库/计算机通识"),
        )];
        let tree = vec![node(
            "知识库",
            "D:/ws/知识库",
            true,
            "",
            vec![node(
                "计算机通识",
                "D:/ws/知识库/计算机通识",
                true,
                "",
                vec![
                    node(
                        "旧.md",
                        "D:/ws/知识库/计算机通识/旧.md",
                        false,
                        "2026-01-01T00:00:00.000Z",
                        vec![],
                    ),
                    node(
                        "新.md",
                        "D:/ws/知识库/计算机通识/新.md",
                        false,
                        "2026-09-01T00:00:00.000Z",
                        vec![],
                    ),
                    node(
                        "图.png",
                        "D:/ws/知识库/计算机通识/图.png",
                        false,
                        "2026-09-02T00:00:00.000Z",
                        vec![],
                    ),
                ],
            )],
        )];
        let docs = recent::collect(&tree, ws, &libs);
        assert_eq!(
            docs.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
            vec!["新.md", "旧.md"],
            "图片不是文档；新的在前"
        );
        assert_eq!(docs[0].library.as_deref(), Some("计算机通识"));
        assert_eq!(docs[0].parent, "知识库/计算机通识");
        assert_eq!(docs[0].title, "新");
        assert_eq!(recent::format_size(2048), "2.0 KB");
        assert_eq!(recent::type_label("a.pdf"), Some("PDF 文档"));
        assert_eq!(recent::type_label("思维导图.MM"), Some("思维导图"));
        assert_eq!(recent::type_label("a.link.json"), Some("链接"));

        let mut s = recent::State::default();
        s.docs = docs;
        let lay = recent::layout(&s, AREA);
        assert_eq!(
            lay.entries
                .iter()
                .filter(|(_, h)| matches!(h, recent::Hit::Doc(_)))
                .count(),
            2
        );
        s.query.set_text("旧");
        assert_eq!(s.filtered().len(), 1);
        let lay = recent::layout(&s, AREA);
        let mut list = DrawList::new();
        recent::paint(
            &mut list,
            AREA,
            &mut s,
            &lay,
            false,
            1_756_800_000_000,
            theme::tokens().palette(false),
        );
        let t = texts(&list);
        // 当前页头已是「最近」；结果数验证实际可操作的行，而非已移除的计数文案。
        assert!(t.contains(&"最近".to_owned()) && t.contains(&"旧".to_owned()));
        assert_eq!(
            lay.entries
                .iter()
                .filter(|(_, h)| matches!(h, recent::Hit::Doc(_)))
                .count(),
            1
        );
        assert!(list.finish().is_ok());
    }

    #[test]
    fn recent_excludes_documents_outside_visible_libraries() {
        let ws = Path::new("D:/ws");
        // 重新加载最近项目时，会略过隐藏的 ai-prompts 资料库。
        let libs = vec![
            ("学习".to_owned(), PathBuf::from("D:/ws/知识库/学习/")),
            ("工作".to_owned(), PathBuf::from("D:/ws/知识库/工作")),
        ];
        let tree = [
            ("笔记.md", "D:/ws/知识库/学习/课程/笔记.md"),
            ("计划.mc", "d:\\ws\\知识库\\工作\\计划.mc"),
            ("SKILL.md", "D:/ws/Agent配置/Skills/example/SKILL.md"),
            ("agent.md", "D:/ws/AI Prompts/Agents/agent.md"),
            ("日记.md", "D:/ws/日记/日记.md"),
            ("根目录.md", "D:/ws/根目录.md"),
            ("旁支.md", "D:/ws/知识库/学习备份/旁支.md"),
        ]
        .map(|(name, path)| node(name, path, false, "2026-09-01T00:00:00.000Z", vec![]));

        let docs = recent::collect(&tree, ws, &libs);
        assert_eq!(
            docs.iter().map(|doc| doc.name.as_str()).collect::<Vec<_>>(),
            vec!["笔记.md", "计划.mc"]
        );
        assert!(recent::collect(&tree, ws, &[]).is_empty());
    }

    #[test]
    fn the_quick_note_file_is_created_once_with_the_heading_template() {
        let ws_dir = tempfile::tempdir().unwrap();
        let ws = ws_dir.path().to_path_buf();
        let path = quick_note::ensure(&ws).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# 小记\n\n");
        std::fs::write(&path, "改过").unwrap();
        quick_note::ensure(&ws).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "改过",
            "已存在的不能被覆盖"
        );
    }

    #[test]
    fn quick_note_uses_new_format_only_when_creating() {
        let ws_dir = tempfile::tempdir().unwrap();
        let ws = ws_dir.path().to_path_buf();
        let path = quick_note::ensure_with_extension(&ws, ".mc").unwrap();
        assert_eq!(path, ws.join("小记.mc"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# 小记\n\n");
        assert_eq!(quick_note::ensure_with_extension(&ws, ".md").unwrap(), path);
        assert!(!ws.join("小记.md").exists());
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&ws).unwrap();
    }

    #[test]
    fn quick_note_reuses_compiled_file_after_markdown_upgrade() {
        let ws_dir = tempfile::tempdir().unwrap();
        let ws = ws_dir.path().to_path_buf();
        let markdown = ws.join("小记.md");
        let compiled = ws.join("小记.mc");
        std::fs::write(&compiled, "<span style=\"color: red\">保留的小记</span>").unwrap();
        let path = quick_note::ensure(&ws).unwrap();
        assert_eq!(path, compiled);
        assert!(!markdown.exists(), "已有 .mc 时不能重新创建空的 .md");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "<span style=\"color: red\">保留的小记</span>"
        );

        // 如果两个路径都存在，已有 Markdown 仍是首选，保持历史行为稳定。
        std::fs::write(&markdown, "# Markdown 优先").unwrap();
        assert_eq!(quick_note::ensure(&ws).unwrap(), markdown);
    }

    #[test]
    fn recent_and_favorites_subtitles_preserve_casing_strip_verbatim_and_respect_boundaries() {
        assert_eq!(
            display_relative_parent(
                Path::new(r"\\?\d:\MyWorkspace\KnowledgeBase\RustNotes\spec.md"),
                Path::new("D:/MYWORKSPACE"),
            ),
            "KnowledgeBase/RustNotes"
        );
        assert_eq!(
            display_relative_parent(Path::new("//?/D:/ws/TopLevel.md"), Path::new("d:\\ws\\"),),
            ""
        );
        assert_eq!(
            display_relative_parent(Path::new("D:/ws-backup/Folder/Note.md"), Path::new("D:/ws"),),
            "D:/ws-backup/Folder"
        );

        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let sub = root.join("MixedCaseLib").join("APIDesign");
        std::fs::create_dir_all(&sub).unwrap();
        let file = sub.join("Architecture.md");
        std::fs::write(&file, "# Arch").unwrap();
        let upper_ws = PathBuf::from(root.to_string_lossy().to_uppercase());
        let libs = vec![("MixedCaseLib".into(), root.join("MixedCaseLib"))];
        let docs = favorites::collect(std::slice::from_ref(&file), &upper_ws, &libs);
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].parent, "MixedCaseLib/APIDesign");
        assert_eq!(docs[0].library.as_deref(), Some("MixedCaseLib"));
    }
}

//! C-008：八个整页（命令面板是 overlay，见 mod.rs 的 command 状态）的
//! macOS 最小页：统一页头（标题 + ← 返回）+ 来自真实数据源的列表 / 空态。
//!
//! 页面不依赖 Windows `App`；画用 `ui::draw` + `ui::theme` 的 palette。
//! 「能进、能看、能返回」——深操作不做就不画 / 不产 hit。

use std::path::PathBuf;

use crate::platform_macos::tabs::PageKind;
use crate::platform_macos::Runtime;
use crate::ui::draw::{DrawList, TextStyle};
use crate::ui::layout::Rect;
use crate::ui::theme::Palette;

pub const ROW_HEIGHT: f32 = 44.0;
pub const ROW_GAP: f32 = 6.0;
const LIST_TOP: f32 = 92.0;
const SIDE: f32 = 40.0;
/// 一页最多画多少行（列表很长就截断；页面仍能看）。
pub const MAX_ROWS: usize = 60;

#[derive(Debug, Clone, PartialEq)]
pub enum PageRowAction {
    OpenPath(PathBuf),
    ToggleTheme,
    ToggleOutline,
    OpenPage(PageKind),
}

#[derive(Debug, Clone)]
pub struct PageRow {
    pub title: String,
    pub meta: String,
    pub action: Option<PageRowAction>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PageHit {
    Back,
    Row(usize),
}

pub fn back_rect(area: Rect) -> Rect {
    Rect::new(
        area.left + 24.0,
        area.top + 20.0,
        area.left + 24.0 + 84.0,
        area.top + 20.0 + 30.0,
    )
}

pub fn row_rect(area: Rect, index: usize) -> Rect {
    let top = area.top + LIST_TOP + index as f32 * (ROW_HEIGHT + ROW_GAP);
    Rect::new(
        area.left + SIDE,
        top,
        (area.right - SIDE).max(area.left + SIDE),
        top + ROW_HEIGHT,
    )
}

fn empty_row(text: &str) -> PageRow {
    PageRow {
        title: text.to_owned(),
        meta: String::new(),
        action: None,
    }
}

fn error_row(text: &str, error: impl std::fmt::Display) -> PageRow {
    PageRow {
        title: text.to_owned(),
        meta: error.to_string(),
        action: None,
    }
}

pub fn rows(rt: &Runtime, page: PageKind) -> Vec<PageRow> {
    let mut out = match page {
        PageKind::Settings => settings_rows(rt),
        PageKind::Templates => template_rows(rt),
        PageKind::Schedule => schedule_rows(rt),
        PageKind::Inbox => inbox_rows(rt),
        PageKind::Favorites => favorites_rows(rt),
        PageKind::Recent => recent_rows(rt),
        PageKind::Graph => graph_rows(rt),
    };
    out.truncate(MAX_ROWS);
    out
}

fn settings_rows(rt: &Runtime) -> Vec<PageRow> {
    vec![
        PageRow {
            title: "外观主题".to_owned(),
            meta: if rt.dark {
                "深色 · 点击切换".to_owned()
            } else {
                "浅色 · 点击切换".to_owned()
            },
            action: Some(PageRowAction::ToggleTheme),
        },
        PageRow {
            title: "右侧栏".to_owned(),
            meta: if rt.outline_visible {
                "显示 · 点击隐藏".to_owned()
            } else {
                "隐藏 · 点击显示".to_owned()
            },
            action: Some(PageRowAction::ToggleOutline),
        },
        PageRow {
            title: "版本".to_owned(),
            meta: format!("Inkcove {}", env!("CARGO_PKG_VERSION")),
            action: None,
        },
        PageRow {
            title: "模板中心".to_owned(),
            meta: "→".to_owned(),
            action: Some(PageRowAction::OpenPage(PageKind::Templates)),
        },
    ]
}

fn template_rows(rt: &Runtime) -> Vec<PageRow> {
    let Some(root) = rt.workspace.as_ref() else {
        return vec![empty_row("还没有打开工作区")];
    };
    let service = mochi_core::templates::TemplateService::new(root);
    match service.ensure_builtins().and_then(|_| service.list()) {
        Ok(items) => {
            if items.is_empty() {
                vec![empty_row("还没有模板")]
            } else {
                items
                    .iter()
                    .map(|template| PageRow {
                        title: template.name.clone(),
                        meta: template.group.clone(),
                        action: None,
                    })
                    .collect()
            }
        }
        Err(error) => vec![error_row("模板加载失败", error)],
    }
}

fn schedule_rows(rt: &Runtime) -> Vec<PageRow> {
    let Some(root) = rt.workspace.as_ref() else {
        return vec![empty_row("还没有打开工作区")];
    };
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let store = mochi_core::agenda::AgendaStore::new(root);
    match store.load() {
        Ok(data) => {
            let mut rows: Vec<PageRow> = data
                .entries
                .iter()
                .filter(|entry| entry.start.starts_with(&today))
                .map(|entry| {
                    let title = if !entry.title.is_empty() {
                        entry.title.clone()
                    } else {
                        entry
                            .detached_task_title
                            .clone()
                            .or_else(|| {
                                entry
                                    .task_id
                                    .as_ref()
                                    .and_then(|id| data.tasks.iter().find(|task| &task.id == id))
                                    .map(|task| task.title.clone())
                            })
                            .unwrap_or_else(|| "日程".to_owned())
                    };
                    let clock = entry.start.get(11..16).unwrap_or(entry.start.as_str());
                    PageRow {
                        title,
                        meta: format!("{clock} · {}", entry.end.get(11..16).unwrap_or("")),
                        action: None,
                    }
                })
                .collect();
            if rows.is_empty() {
                rows.push(empty_row(&format!("{today} · 今天没有日程")));
            }
            rows
        }
        Err(error) => vec![error_row("日程加载失败", error)],
    }
}

fn inbox_rows(rt: &Runtime) -> Vec<PageRow> {
    let Some(root) = rt.workspace.as_ref() else {
        return vec![empty_row("还没有打开工作区")];
    };
    let service = mochi_core::capture::CaptureService::new(root);
    let _ = service.initialize();
    let items = service.list_items("all");
    if items.is_empty() {
        return vec![empty_row("收件箱是空的")];
    }
    items
        .iter()
        .map(|item| {
            let title = item
                .content
                .lines()
                .next()
                .unwrap_or("")
                .trim()
                .to_owned();
            PageRow {
                title: if title.is_empty() {
                    "（无标题）".to_owned()
                } else {
                    title
                },
                meta: format!("{} · {}", item.status, item.source),
                action: None,
            }
        })
        .collect()
}

fn favorites_rows(rt: &Runtime) -> Vec<PageRow> {
    let Some(root) = rt.workspace.as_ref() else {
        return vec![empty_row("还没有打开工作区")];
    };
    match mochi_core::favorites::Favorites::load(root) {
        Ok(favorites) => {
            let paths = favorites.paths();
            if paths.is_empty() {
                vec![empty_row("还没有收藏")]
            } else {
                paths
                    .into_iter()
                    .map(|path| PageRow {
                        title: path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.to_string_lossy().into_owned()),
                        meta: path
                            .strip_prefix(root)
                            .map(|rel| rel.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        action: Some(PageRowAction::OpenPath(path)),
                    })
                    .collect()
            }
        }
        Err(error) => vec![error_row("收藏加载失败", error)],
    }
}

fn recent_rows(rt: &Runtime) -> Vec<PageRow> {
    if let Some(snapshot) = rt.home_snapshot.as_ref() {
        let docs = &snapshot.dashboard.recent_documents;
        if docs.is_empty() {
            return vec![empty_row("还没有最近文档")];
        }
        return docs
            .iter()
            .map(|doc| PageRow {
                title: doc.title.clone(),
                meta: doc.subtitle.clone(),
                action: Some(PageRowAction::OpenPath(doc.path.clone())),
            })
            .collect();
    }
    // 还没算过快照（例如刚换工作区）：退回文件列表。
    if rt.files.is_empty() {
        return vec![empty_row("还没有最近文档")];
    }
    rt.files
        .iter()
        .take(20)
        .map(|path| PageRow {
            title: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned()),
            meta: path
                .strip_prefix(rt.workspace.as_deref().unwrap_or(path))
                .map(|rel| rel.to_string_lossy().into_owned())
                .unwrap_or_default(),
            action: Some(PageRowAction::OpenPath(path.clone())),
        })
        .collect()
}

fn graph_rows(rt: &Runtime) -> Vec<PageRow> {
    let Some(snapshot) = rt.home_snapshot.as_ref() else {
        return vec![empty_row("还没有知识图谱数据")];
    };
    let graph = &snapshot.analytics.graph;
    if graph.note_count == 0 && graph.central_nodes.is_empty() {
        return vec![empty_row("工作区里还没有可成图的笔记")];
    }
    let mut rows = vec![PageRow {
        title: format!("笔记 {}", graph.note_count),
        meta: format!(
            "本地链接 {} · 孤立 {}",
            graph.local_link_count, graph.isolated_note_count
        ),
        action: None,
    }];
    for node in &graph.central_nodes {
        rows.push(PageRow {
            title: node.title.clone(),
            meta: format!("{} 条链接 · 分数 {}", node.link_count, node.score),
            action: None,
        });
    }
    rows
}

fn subtitle(_rt: &Runtime, page: PageKind) -> String {
    match page {
        PageKind::Settings => "这些开关立即生效（会话内）".to_owned(),
        PageKind::Templates => "当前工作区的模板".to_owned(),
        PageKind::Schedule => format!(
            "今天 · {}",
            chrono::Local::now().format("%Y-%m-%d")
        ),
        PageKind::Inbox => "收件箱条目".to_owned(),
        PageKind::Favorites => "收藏的文档".to_owned(),
        PageKind::Recent => "最近编辑的文档（点击打开）".to_owned(),
        PageKind::Graph => "工作区知识图谱概览".to_owned(),
    }
}

pub fn hit(rt: &Runtime, page: PageKind, area: Rect, x: f32, y: f32) -> Option<PageHit> {
    if back_rect(area).contains(x, y) {
        return Some(PageHit::Back);
    }
    let rows = rows(rt, page);
    for (index, row) in rows.iter().enumerate() {
        if row_rect(area, index).contains(x, y) {
            if row.action.is_some() {
                return Some(PageHit::Row(index));
            }
            return None;
        }
    }
    None
}

pub fn paint(rt: &Runtime, page: PageKind, list: &mut DrawList, area: Rect, p: &Palette) {
    if area.is_empty() {
        return;
    }
    list.rect(area, p.background);
    list.push_clip(area);
    // 页头
    let title = page.title();
    list.text(
        Rect::new(
            area.left + SIDE + 96.0,
            area.top + 16.0,
            area.right - SIDE,
            area.top + 56.0,
        ),
        title,
        TextStyle::Title,
        p.foreground,
    );
    let back = back_rect(area);
    list.rounded_rect(back, 6.0, p.surface);
    list.text_aligned(
        back,
        "← 返回".to_owned(),
        TextStyle::Label,
        p.foreground,
        crate::ui::draw::Align::Center,
    );
    list.text(
        Rect::new(
            area.left + SIDE,
            area.top + 58.0,
            area.right - SIDE,
            area.top + 80.0,
        ),
        subtitle(rt, page),
        TextStyle::Caption,
        p.muted,
    );
    // 列表
    let rows = rows(rt, page);
    for (index, row) in rows.iter().enumerate() {
        let r = row_rect(area, index);
        if r.bottom > area.bottom - 30.0 {
            break;
        }
        let clickable = row.action.is_some();
        if clickable {
            list.rounded_rect(r, 8.0, p.surface);
        }
        let title_rect = Rect::new(r.left + 16.0, r.top, r.right - 260.0, r.bottom);
        list.text(
            title_rect,
            row.title.clone(),
            TextStyle::Body,
            if clickable { p.foreground } else { p.muted },
        );
        list.text_aligned(
            Rect::new(r.right - 250.0, r.top, r.right - 16.0, r.bottom),
            row.meta.clone(),
            TextStyle::Caption,
            p.muted,
            crate::ui::draw::Align::Trailing,
        );
    }
    // 页脚
    list.text(
        Rect::new(
            area.left + SIDE,
            area.bottom - 30.0,
            area.right - SIDE,
            area.bottom - 8.0,
        ),
        "Esc / ← 返回".to_owned(),
        TextStyle::Caption,
        p.muted,
    );
    list.pop_clip();
}

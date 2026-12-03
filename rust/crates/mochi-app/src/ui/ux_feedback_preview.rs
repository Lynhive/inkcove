//! 直接基于纯 UI 状态渲染控件交互反馈预览，无需打开应用或工作区。
use std::path::{Path, PathBuf};

use mochi_core::search::saved::SavedSearch;
use windows::Win32::Foundation::HWND;

use super::chrome::{Chrome, ChromeState, RightPanel, WorkspaceView};
use super::draw::{DrawList, TextStyle};
use super::layout::Rect;
use super::search::{self, SearchHit, SearchState};
use super::sidebar::{self, SidebarHit, SidebarModel};
use super::theme::{self, Palette};
use super::widgets::TextField;

const VIEW: Rect = Rect {
    left: 0.0,
    top: 0.0,
    right: 1120.0,
    bottom: 720.0,
};

/// Write the search preview to `output`, plus sibling `-dialogs.png` and `-chrome.png` files.
pub fn snapshot(output: &Path, dark: bool) -> windows::core::Result<()> {
    let mut renderer = crate::gfx::Renderer::new()?;
    let target = renderer.prepare_snapshot(2240, 1440, 192.0)?;
    let p = theme::configured_palette(dark);
    let stem = output.file_stem().unwrap_or_default().to_string_lossy();
    let outputs = [
        output.to_path_buf(),
        output.with_file_name(format!("{stem}-dialogs.png")),
        output.with_file_name(format!("{stem}-chrome.png")),
    ];
    for (page, path) in outputs.iter().enumerate() {
        let mut list = DrawList::new();
        list.rect(VIEW, p.background);
        list.text(
            Rect::new(24.0, 18.0, 1096.0, 52.0),
            if dark {
                "交互反馈预览 · 深色"
            } else {
                "交互反馈预览 · 浅色"
            },
            TextStyle::Large,
            p.foreground,
        );
        match page {
            0 => search_page(&mut list, &p),
            1 => dialogs_page(&mut list, &p),
            _ => chrome_page(&mut list, &p, dark),
        }
        list.clear_carets();
        debug_assert!(list.finish().is_ok());
        renderer.present(HWND::default(), p.background, &list)?;
        renderer.save_snapshot(&target, path)?;
    }
    Ok(())
}

fn label(list: &mut DrawList, x: f32, y: f32, width: f32, text: &str, p: &Palette) {
    list.text(
        Rect::from_size(x, y, width, 26.0),
        text,
        TextStyle::Label,
        p.muted,
    );
}

fn search_page(list: &mut DrawList, p: &Palette) {
    let left = Rect::new(16.0, 100.0, 552.0, 690.0);
    let right = Rect::new(568.0, 100.0, 1104.0, 690.0);
    label(list, 24.0, 74.0, 512.0, "保存查询 · 悬停", p);
    label(
        list,
        576.0,
        74.0,
        512.0,
        "删除查询 · 悬停 / 保存按钮禁用",
        p,
    );

    let mut query = SearchState::default();
    query.query.set_text("哈希表");
    query.options.case_sensitive = true;
    query.filters_open = true;
    query.syntax_help_open = true;
    query.options.extensions = vec![".md".into()];
    let layout = search::layout(&query, left);
    query.hover = Some(SearchHit::SaveQuery);
    list.push_clip(left);
    search::paint(list, &mut query, &layout, left, p);
    list.pop_clip();

    let mut saved = SearchState {
        saved_queries: vec![
            saved_query("本周待复习", "[状态:待复习]"),
            saved_query("算法与数据结构", "tag:算法"),
        ],
        history: vec!["哈希表".into(), "二叉树".into(), "操作系统".into()],
        ..Default::default()
    };
    let layout = search::layout(&saved, right);
    saved.hover = Some(SearchHit::RemoveSaved(1));
    list.push_clip(right);
    search::paint(list, &mut saved, &layout, right, p);
    list.pop_clip();
}

fn saved_query(name: &str, query: &str) -> SavedSearch {
    SavedSearch {
        id: name.into(),
        name: name.into(),
        query: query.into(),
        options: Default::default(),
    }
}

fn dialogs_page(list: &mut DrawList, p: &Palette) {
    let left = Rect::new(16.0, 110.0, 552.0, 690.0);
    let right = Rect::new(568.0, 110.0, 1104.0, 690.0);
    label(list, 24.0, 74.0, 512.0, "新建链接 · 关闭按钮悬停", p);
    label(list, 576.0, 74.0, 512.0, "映射文件夹 · 关闭按钮悬停", p);

    let mut link = super::widgets::Dialog::form(
        mochi_i18n::text("ui.link_create.title"),
        "",
        vec![
            super::widgets::DialogField::new(
                mochi_i18n::text("ui.link_create.field.name"),
                super::widgets::TextField::localized("ui.link_create.placeholder.name")
                    .with_text("Inkcove 官网"),
            ),
            super::widgets::DialogField::new(
                mochi_i18n::text("ui.link_create.field.url"),
                super::widgets::TextField::new("https://").with_text("https://example.com"),
            ),
        ],
        vec![
            super::widgets::DialogButton {
                label: mochi_i18n::text("ui.common.cancel").into(),
                kind: super::widgets::ButtonKind::Ghost,
                action: (),
            },
            super::widgets::DialogButton {
                label: mochi_i18n::text("ui.common.create").into(),
                kind: super::widgets::ButtonKind::Primary,
                action: (),
            },
        ],
        (),
    );
    link.hover = Some(super::widgets::DIALOG_CLOSE_HOVER);
    list.push_clip(left);
    link.paint(list, left, p);
    list.pop_clip();

    let mut mapped = super::mapped_folder::State::new(PathBuf::new(), &["**".into()], &[]);
    mapped.name.set_text("工作资料");
    mapped.hover = Some(super::mapped_folder::Hit::Close);
    list.push_clip(right);
    mapped.paint(list, right, p);
    list.pop_clip();
}

fn chrome_page(list: &mut DrawList, p: &Palette, dark: bool) {
    let export_area = Rect::new(16.0, 110.0, 552.0, 690.0);
    label(list, 24.0, 74.0, 512.0, "导出 · 关闭与取消分别反馈", p);
    let mut export = super::export_dialog::State::new("哈希表.md".into(), "pdf".into());
    export.hover = Some(super::export_dialog::CLOSE_HIT);
    list.push_clip(export_area);
    export.paint(list, export_area, p);
    list.pop_clip();

    label(list, 580.0, 94.0, 516.0, "侧栏刷新 · 悬停", p);
    sidebar_header(
        list,
        Rect::new(580.0, 126.0, 1096.0, 276.0),
        SidebarHit::Refresh,
        p,
    );
    label(list, 580.0, 302.0, 516.0, "清除树搜索 · 悬停", p);
    sidebar_header(
        list,
        Rect::new(580.0, 334.0, 1096.0, 484.0),
        SidebarHit::SearchClear,
        p,
    );

    let state = ChromeState {
        dark,
        view: WorkspaceView::Editor,
        navigation_collapsed: true,
        sidebar_visible: false,
        ai_panel_open: true,
        ai_panel_width: 516.0,
        outline_in_ai_sidebar: true,
        right_panel: RightPanel::Outline,
        right_toolbar_hover: Some(RightPanel::Comments),
        ..Default::default()
    };
    let chrome = Chrome::build(&state, Rect::new(200.0, 550.0, 1096.0, 690.0));
    let toolbar = chrome.tree.rect(chrome.right_sidebar_toolbar);
    label(
        list,
        toolbar.left,
        toolbar.top - 34.0,
        toolbar.width(),
        "右侧工具栏 · 评论按钮悬停",
        p,
    );
    list.push_clip(toolbar);
    chrome.paint(&state, list);
    list.pop_clip();
}

fn sidebar_header(list: &mut DrawList, area: Rect, hover: SidebarHit, p: &Palette) {
    let field = TextField::new("搜索文件名…").with_text("哈希");
    let rows = [crate::shell::Row {
        name: "哈希表.md".into(),
        path: PathBuf::from("哈希表.md"),
        depth: 0,
        is_dir: false,
        is_mapped_folder: false,
        expanded: false,
        has_children: false,
    }];
    let model = SidebarModel {
        icons: None,
        title: "知识库",
        rows: &rows,
        child_counts: None,
        pending_child_counts: None,
        loading_paths: Vec::new(),
        active_path: None,
        selected_row: None,
        hover_row: None,
        action_hover: Some(hover),
        search: &field,
        search_focused: false,
        all_expanded: false,
        editing: None,
        drop_indicator: None,
    };
    let layout = sidebar::layout(&model, area, 0.0);
    list.rounded_rect(area, 8.0, p.surface);
    list.rounded_border(area, 8.0, p.border);
    sidebar::paint(list, area, &model, &layout, p);
}

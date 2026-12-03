//! 富内容排版：对象卡片、分页列表、图片和互动演示占位卡。
use super::super::draw::DrawCmd;
use super::*;
use mochi_core::app_settings::SettingValue;
use std::path::PathBuf;

struct Workspace {
    path: PathBuf,
    _directory: tempfile::TempDir,
}

impl Workspace {
    fn new() -> Self {
        let path_dir = tempfile::tempdir().unwrap();
        let path = path_dir.path().to_path_buf();
        set_workspace_root(Some(path.clone()));
        Self {
            path,
            _directory: path_dir,
        }
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        set_workspace_root(None);
        crate::ui::settings_values::reset();
    }
}

/// 只有文件头的 PNG：排版只读取尺寸。
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
    bytes
}

fn prefs(html: bool, images: bool) {
    crate::ui::settings_values::override_for_preview(&[
        (
            mochi_core::ai::rich_response::HTML_SETTING,
            SettingValue::Bool(html),
        ),
        (
            mochi_core::ai::rich_response::IMAGES_SETTING,
            SettingValue::Bool(images),
        ),
    ]);
}

#[allow(clippy::type_complexity)]
fn cards(layout: &Layout) -> Vec<(&str, Option<bool>, Option<(usize, usize)>)> {
    layout
        .items
        .iter()
        .filter_map(|item| match item {
            Item::ObjectCard {
                label, row, page, ..
            } => Some((label.as_str(), *row, *page)),
            _ => None,
        })
        .collect()
}

fn center(r: Rect) -> (f32, f32) {
    ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
}

const INTERACTIVE: &str = "```html\n<!doctype html><html><head><meta name=\"mochi-interactive\" content=\"height=300\"><title>冒泡排序</title></head><body><button id=\"b\">下一步</button></body></html>\n```";

#[test]
fn a_lone_object_link_becomes_a_card_but_links_in_sentences_stay_text() {
    let _ws = Workspace::new();
    let result = layout(
        "已创建：\n\n[发布计划](inkcove://open?path=%E7%AC%94%E8%AE%B0%2F%E8%AE%A1%E5%88%92.md)\n\n另见 [日程](inkcove://agenda?date=2026-10-21) 中的安排。",
        400.0,
        false,
    );
    let found = cards(&result);
    assert_eq!(found, vec![("发布计划", None, None)]);
    let card = result
        .items
        .iter()
        .find_map(|item| match item {
            Item::ObjectCard { rect, detail, .. } => Some((*rect, detail.clone())),
            _ => None,
        })
        .unwrap();
    assert!(card.1.contains("笔记/计划.md"));
    let (x, y) = center(card.0);
    assert_eq!(
        result.link_at(x, y, None).as_deref(),
        Some("inkcove://open?path=%E7%AC%94%E8%AE%B0%2F%E8%AE%A1%E5%88%92.md")
    );
    // 句子中的墨池链接仍然是行内链接。
    assert!(result
        .items
        .iter()
        .any(|item| matches!(item, Item::Text { run, .. } if run.text.contains("日程"))));
    // 普通网页链接单独成段也不是卡片。
    let web = layout("[示例](https://example.com)", 400.0, false);
    assert!(cards(&web).is_empty());
}

#[test]
fn object_lists_paginate_and_only_the_current_page_is_clickable() {
    let _ws = Workspace::new();
    let source = (1..=7)
        .map(|i| format!("- [文档 {i}](inkcove://open?path=docs%2F{i}.md)"))
        .collect::<Vec<_>>()
        .join("\n");
    let result = layout(&source, 420.0, false);
    let found = cards(&result);
    assert_eq!(found.len(), 7);
    assert_eq!(found[0].2, Some((0, 0)));
    assert_eq!(found[5].2, Some((0, 1)));
    assert_eq!(found[1].1, Some(true));
    assert_eq!(found[5].1, Some(false));
    let (anchor, pages) = result
        .page_counts()
        .map(|(id, pages)| (id.anchor, pages))
        .next()
        .unwrap();
    assert_eq!(pages, 2);

    let first_row = result
        .items
        .iter()
        .find_map(|item| match item {
            Item::ObjectCard { rect, .. } => Some(*rect),
            _ => None,
        })
        .unwrap();
    let (x, y) = center(first_row);
    assert_eq!(
        result.link_at(x, y, None).as_deref(),
        Some("inkcove://open?path=docs%2F1.md")
    );
    let mut offsets = Offsets::new();
    offsets.insert(page_id(anchor), 1.0);
    assert_eq!(
        result.link_at(x, y, Some(&offsets)).as_deref(),
        Some("inkcove://open?path=docs%2F6.md")
    );

    // 第一页只有“下一页”，第二页只有“上一页”。
    let pager = result
        .items
        .iter()
        .find_map(|item| match item {
            Item::Pager { rect, page: 0, .. } => Some(*rect),
            _ => None,
        })
        .unwrap();
    let next = center(rich::pager_button(pager, true));
    let prev = center(rich::pager_button(pager, false));
    assert_eq!(
        result
            .link_at(next.0, next.1, None)
            .and_then(|t| UiAction::parse(&t)),
        Some(UiAction::Page { anchor, page: 1 })
    );
    assert_eq!(result.link_at(prev.0, prev.1, None), None);
    assert_eq!(
        result
            .link_at(prev.0, prev.1, Some(&offsets))
            .and_then(|t| UiAction::parse(&t)),
        Some(UiAction::Page { anchor, page: 0 })
    );

    // 只画当前页的行。
    let p = theme::tokens().palette(false);
    let mut list = DrawList::new();
    result.paint_scrolled(
        &mut list,
        (0.0, 0.0),
        Rect::new(0.0, 0.0, 420.0, 1000.0),
        p,
        None,
        false,
        Some(&offsets),
        None,
    );
    let texts = list
        .cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(texts.iter().any(|t| t == "文档 6"));
    assert!(!texts.iter().any(|t| t == "文档 1"));
    assert!(texts.iter().any(|t| t == "2 / 2"));

    // 列表项带有说明文字时不是对象列表。
    let described = layout("- [文档](inkcove://open?path=a.md) 说明", 420.0, false);
    assert!(cards(&described).is_empty());
}

#[test]
fn workspace_images_keep_their_aspect_ratio_and_outside_files_are_refused() {
    let ws = Workspace::new();
    std::fs::create_dir_all(ws.path.join("知识库")).unwrap();
    std::fs::write(ws.path.join("知识库/架构.png"), png(1600, 800)).unwrap();
    let outside_dir = tempfile::tempdir().unwrap();
    let outside = outside_dir.path().join("fixture.png");
    std::fs::write(&outside, png(10, 10)).unwrap();

    let result = layout(
        &format!(
            "![系统架构](知识库/架构.png)\n\n![外部]({})",
            mochi_core::paths::forward_slash_path(&outside)
        ),
        700.0,
        false,
    );
    let pictures = result
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Picture { rect, src, alt } => Some((*rect, src.clone(), alt.clone())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(pictures.len(), 1);
    let (rect, src, alt) = &pictures[0];
    assert_eq!(alt, "系统架构");
    assert!(src.ends_with("架构.png"));
    assert_eq!(rect.width(), 560.0);
    assert_eq!(rect.height(), 280.0);
    // 点击图片在墨池中打开原图。
    let (x, y) = center(*rect);
    let target = result.link_at(x, y, None).unwrap();
    assert!(target.starts_with("inkcove://open?path="), "{target}");
    assert!(result.items.iter().any(|item| matches!(
        item,
        Item::Text { run, .. } if run.text.contains("外部")
    )));

    // 关闭图片后，知识库图片变成在墨池中打开原图的链接。
    prefs(true, false);
    let links = layout("![系统架构](知识库/架构.png)", 700.0, false);
    assert!(!links
        .items
        .iter()
        .any(|item| matches!(item, Item::Picture { .. })));
    assert!(links
        .links
        .iter()
        .all(|link| link.target.starts_with("inkcove://open?path=")));
    assert!(!links.links.is_empty());
}

#[test]
fn remote_images_reserve_space_until_their_size_is_known() {
    let _ws = Workspace::new();
    let source = "![示意图](https://example.com/diagram.png)";
    let size = |layout: &Layout| {
        layout
            .items
            .iter()
            .find_map(|item| match item {
                Item::Picture { rect, .. } => Some((rect.width(), rect.height())),
                _ => None,
            })
            .unwrap()
    };
    let before = layout(source, 600.0, false);
    assert_eq!(size(&before), (360.0, 202.5));
    set_image_size("https://example.com/diagram.png", (400, 800));
    let after = layout(source, 600.0, false);
    assert_eq!(size(&after), (180.0, 360.0));

    let p = theme::tokens().palette(false);
    let mut list = DrawList::new();
    after.paint(&mut list, (0.0, 0.0), Rect::new(0.0, 0.0, 600.0, 900.0), p);
    assert!(list.cmds().iter().any(|c| matches!(
        c,
        DrawCmd::Image { src, thumbnail: true, .. } if src == "https://example.com/diagram.png"
    )));
}

#[test]
fn render_switches_fall_back_to_links_and_source() {
    let _ws = Workspace::new();
    prefs(false, false);
    let result = layout(
        &format!("![示意图](https://example.com/a.png)\n\n{INTERACTIVE}"),
        500.0,
        false,
    );
    assert!(!result
        .items
        .iter()
        .any(|item| matches!(item, Item::Picture { .. } | Item::EmbedCard { .. })));
    assert!(result.embeds().is_empty());
    // 图片变成指向原地址的链接文字，HTML 显示为代码。
    assert!(result
        .links
        .iter()
        .any(|link| link.target == "https://example.com/a.png"));
    assert!(result
        .items
        .iter()
        .any(|item| matches!(item, Item::CodeHeader { language, .. } if language == "html")));

    prefs(true, true);
    let enabled = layout(
        &format!("![示意图](https://example.com/a.png)\n\n{INTERACTIVE}"),
        500.0,
        false,
    );
    assert!(enabled
        .items
        .iter()
        .any(|item| matches!(item, Item::Picture { .. })));
    assert_eq!(enabled.embeds().len(), 1);
}

#[test]
fn interactive_html_becomes_a_runnable_card_only_when_complete() {
    let _ws = Workspace::new();
    let result = layout(INTERACTIVE, 500.0, false);
    let embed = &result.embeds()[0];
    assert_eq!(embed.title, "冒泡排序");
    assert!(embed.ready);
    assert_eq!(embed.rect.height(), 300.0);
    let (x, y) = center(embed.rect);
    assert_eq!(
        result.link_at(x, y, None).and_then(|t| UiAction::parse(&t)),
        Some(UiAction::RunEmbed {
            anchor: embed.anchor
        })
    );
    assert_eq!(result.embed(embed.anchor).unwrap().title, "冒泡排序");

    // 流式输出中还没写完的页面不能运行。
    let partial = layout(
        "```html\n<html><head><meta name=\"mochi-interactive\"></head><body><script>let a",
        500.0,
        false,
    );
    let embed = &partial.embeds()[0];
    assert!(!embed.ready);
    let (x, y) = center(embed.rect);
    assert_eq!(partial.link_at(x, y, None), None);

    // 没有标记的 HTML 仍是普通代码块。
    let plain = layout("```html\n<p>hi</p>\n```", 500.0, false);
    assert!(plain.embeds().is_empty());
}

#[test]
fn ui_actions_round_trip_and_reject_garbage() {
    for action in [
        UiAction::Page {
            anchor: 12,
            page: 3,
        },
        UiAction::RunEmbed { anchor: 0 },
    ] {
        assert_eq!(UiAction::parse(&action.target()), Some(action));
    }
    for bad in [
        "mochi-ai-ui:page/1",
        "mochi-ai-ui:run/x",
        "mochi-ai-ui:run/1/2",
        "mochi-ai-ui:delete/1",
        "inkcove://open?path=a.md",
    ] {
        assert_eq!(UiAction::parse(bad), None, "{bad}");
    }
}

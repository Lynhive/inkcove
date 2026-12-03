use super::*;
use crate::ui::{block_markers, comment_anchors, editor::TextBuffer, live, rich};
use std::ops::Range;
use std::path::Path;

const HEADING_ID: &str = "block_00000000-0000-4000-8000-000000000101";
const CODE_ID: &str = "block_00000000-0000-4000-8000-000000000102";

// One imported note exercises the boundaries shared by the editor, clipboard,
// comment anchors, static export and persisted block identities.
const MIXED: &str = concat!(
    "---\r\n",
    "title: 混合 Markdown 😀\r\n",
    "---\r\n",
    "<!-- mochi:block block_00000000-0000-4000-8000-000000000101 -->\r\n",
    "混合 Markdown🙂\r\n",
    "================\r\n\r\n",
    "前文 [指南][guide]，脚注[^注😀]<br/>**锚点😀** &amp; 尾声\r\n\r\n",
    "<!-- imported-comment\r\n",
    "# hidden-heading\r\n",
    "| hidden | table |\r\n",
    "-->\r\n\r\n",
    "> [!NOTE] 提示\r\n",
    "> 中文内容<br>第二行\r\n",
    ">> 深层引用🙂\r\n\r\n",
    "<!-- mochi-ext target=\"future-widget\" payload=\"原样保留😀\" -->\r\n",
    "<!-- mochi-table v=\"1\" borders=\"three-line\" -->\r\n",
    "| 表达式 | 说明 |\r\n",
    "| :--- | ---: |\r\n",
    "| `a|b` | 中文 &amp; 值 |\r\n\r\n",
    "<img\r\n",
    " src=\"photo.png\"\r\n",
    " alt=\"图片🙂\" width=\"120\"\r\n",
    "/>\r\n\r\n",
    "<hr />\r\n\r\n",
    ":::mochi-highlight color=\"blue\" title=\"保留容器\"\r\n",
    "容器 **正文🙂**\r\n",
    ":::\r\n\r\n",
    "<p align=\"center\">居中 **内容🙂**</p>\r\n\r\n",
    "$$x^2 + y^2$$\r\n\r\n",
    "<!-- mochi:block block_00000000-0000-4000-8000-000000000102 -->\r\n",
    "<!-- mochi-code-block title=\"示例😀\" collapsed=\"false\" -->\r\n",
    "```rust\r\n",
    "println!(\"中文😀\");\r\n",
    "```\r\n\r\n",
    "inkcove://ai-locate?session=s&message=m&title=AI&snippet=hello\r\n\r\n",
    "inkcove://open?path=%E7%9F%A5%E8%AF%86%E5%BA%93%2F%E7%9B%AE%E6%A0%87.md&view=card\r\n\r\n",
    "```mochi-interactive\r\n",
    "<!doctype html><html><body><button>继续</button></body></html>\r\n",
    "```\r\n\r\n",
    "[guide]: https://example.test/guide \"指南\"\r\n",
    "[^注😀]: 脚注 **正文🙂**\r\n",
);

struct PreferencesGuard(crate::ui::editor_preferences::Preferences);

impl PreferencesGuard {
    fn rendered() -> Self {
        let current = crate::ui::editor_preferences::current();
        let mut rendered = current.clone();
        rendered.live_line_source = false;
        crate::ui::editor_preferences::set(rendered);
        Self(current)
    }
}

impl Drop for PreferencesGuard {
    fn drop(&mut self) {
        crate::ui::editor_preferences::set(self.0.clone());
    }
}

fn source_range(source: &str, text: &str) -> Range<usize> {
    let start = source.find(text).unwrap();
    start..start + text.len()
}

fn without_identity_lines(source: &str) -> String {
    let mut text = String::new();
    let mut cursor = 0;
    for range in block_markers::hidden_ranges(source) {
        text.push_str(&source[cursor..range.start]);
        cursor = range.end;
    }
    text.push_str(&source[cursor..]);
    text
}

#[test]
fn mixed_import_keeps_bytes_and_existing_cards_through_cached_layout_and_export() {
    let _preferences = PreferencesGuard::rendered();
    let buffer = TextBuffer::new(MIXED);
    let identity = buffer.identity();
    let document =
        mochi_core::document_blocks::document_from_source(Path::new("混合.md"), MIXED).unwrap();
    assert_eq!(document.source().as_bytes(), MIXED.as_bytes());

    let parsed = parse_ranged(buffer.text());
    assert!(
        matches!(&parsed.blocks[0].block, Block::Heading { level: 1, text } if text == "混合 Markdown🙂")
    );
    assert_eq!(
        block_markers::StableIdIndex::new(MIXED).id_before(MIXED, parsed.blocks[0].start),
        Some(HEADING_ID.to_owned())
    );
    for block in &parsed.blocks {
        assert!(MIXED.get(block.start..block.end).is_some());
        assert!(block.end <= MIXED.len());
    }
    assert!(parsed
        .blocks
        .iter()
        .any(|b| matches!(b.block, Block::Container(_))));
    assert!(
        parsed
            .blocks
            .iter()
            .any(|b| matches!(b.block, Block::Aligned { .. })),
        "expected the centered paragraph in {:#?}",
        parsed.blocks
    );
    assert!(parsed
        .blocks
        .iter()
        .any(|b| matches!(b.block, Block::Math(_))));
    assert!(parsed
        .blocks
        .iter()
        .any(|b| matches!(b.block, Block::AiLocator(_))));
    assert!(parsed
        .blocks
        .iter()
        .any(|b| matches!(b.block, Block::ObjectReference(_))));
    assert!(parsed
        .blocks
        .iter()
        .any(|b| matches!(b.block, Block::Interactive(_))));
    assert!(parsed
        .blocks
        .iter()
        .any(|b| matches!(b.block, Block::Image { .. })));
    assert!(parsed
        .blocks
        .iter()
        .any(|b| matches!(b.block, Block::Divider)));
    let code = parsed
        .blocks
        .iter()
        .find(|b| matches!(b.block, Block::Code { .. }))
        .unwrap();
    assert_eq!(
        &MIXED[code.start..code.end],
        "```rust\r\nprintln!(\"中文😀\");\r\n```"
    );
    assert_eq!(
        crate::ui::code_blocks::metadata(MIXED, code.start).1.title,
        "示例😀"
    );

    let table = parsed
        .blocks
        .iter()
        .find(|b| matches!(b.block, Block::Table { .. }))
        .unwrap();
    let (_, metadata) = mochi_core::table_style::metadata_before(MIXED, table.start);
    assert_eq!(
        metadata.borders,
        mochi_core::table_style::TableBorders::parse("three-line").unwrap()
    );

    let mut layouts = LayoutCache::default();
    let mut mappings = live::MappingCache::default();
    for width in [240.0, 720.0] {
        let direct = live::layout(MIXED, None, width, &|_| Some((240, 120)));
        for _ in 0..2 {
            let cached = live::layout_cached(
                MIXED,
                parsed.clone(),
                None,
                width,
                &|_| Some((240, 120)),
                &mut layouts,
                &mut mappings,
            );
            assert_eq!(cached.layout.lines, direct.layout.lines);
            assert_eq!(cached.layout.height, direct.layout.height);
            assert_eq!(cached.source().as_bytes(), MIXED.as_bytes());
        }

        let exported = layout_live(&parsed.blocks, MIXED, None, width, &|_| Some((240, 120)));
        let mut draw = DrawList::new();
        paint_export_in(
            &mut draw,
            Rect::from_size(0.0, 0.0, width, exported.height + 100.0),
            &exported,
            0.0,
            None,
            theme::tokens().palette(false),
        );
        let painted: String = draw
            .cmds()
            .iter()
            .filter_map(|command| match command {
                crate::ui::draw::DrawCmd::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        for hidden in [
            "mochi:block",
            "mochi-ext",
            "mochi-table",
            "mochi-code-block",
            "imported-comment",
            "hidden-heading",
        ] {
            assert!(
                !painted.contains(hidden),
                "export exposed {hidden:?}: {painted:?}"
            );
        }
        assert!(painted.contains("锚点😀"));
        assert!(draw.finish().is_ok());
    }
    assert_eq!(buffer.text().as_bytes(), MIXED.as_bytes());
    assert_eq!(buffer.identity(), identity);
    assert!(!buffer.dirty());
    assert!(!buffer.can_undo());
}

#[test]
fn mixed_visible_copy_and_comment_anchors_survive_breaks_and_identity_round_trip() {
    let _preferences = PreferencesGuard::rendered();
    let mut buffer = TextBuffer::new(MIXED);
    let selected_source = source_range(MIXED, "<br/>**锚点😀** &amp; 尾声");
    buffer.set_cursor(selected_source.start, false);
    buffer.set_cursor(selected_source.end, true);
    let visible = live::layout(MIXED, Some(selected_source.start), 720.0, &|_| None);
    assert_eq!(visible.selected_text(&buffer), "\n锚点😀 & 尾声");
    assert_eq!(
        rich::selected_markdown(&buffer),
        "<br/>**锚点😀** &amp; 尾声"
    );

    let anchor = comment_anchors::create(MIXED, selected_source.clone(), "text").unwrap();
    assert_eq!(anchor.selected_text, "\n锚点😀 & 尾声");
    assert_eq!(
        comment_anchors::resolve(MIXED, &anchor),
        Some(selected_source.clone())
    );

    let conversion =
        mochi_core::document_blocks::prepare_conversion(Path::new("混合.md"), MIXED).unwrap();
    let converted = &conversion.converted_source;
    let expected = source_range(converted, "<br/>**锚点😀** &amp; 尾声");
    assert_eq!(
        comment_anchors::resolve(converted, &anchor),
        Some(expected.clone())
    );
    assert_eq!(
        block_markers::remap_offset(MIXED, converted, selected_source.start),
        expected.start
    );
    assert_eq!(
        block_markers::remap_offset(MIXED, converted, selected_source.end),
        expected.end
    );
    let moved = converted.replacen("混合 Markdown🙂", "新增标题\r\n\r\n混合 Markdown🙂", 1);
    assert_eq!(
        comment_anchors::resolve(&moved, &anchor),
        Some(source_range(&moved, "<br/>**锚点😀** &amp; 尾声"))
    );

    buffer.set_cursor(visible.parsed.body_start, false);
    buffer.set_cursor(MIXED.len(), true);
    let copied = visible.selected_text(&buffer);
    for hidden in [
        "mochi:block",
        "mochi-ext",
        "mochi-table",
        "mochi-code-block",
        "imported-comment",
        "hidden-heading",
        "[guide]:",
        "https://example.test/guide",
    ] {
        assert!(
            !copied.contains(hidden),
            "visible clipboard exposed {hidden:?}: {copied:?}"
        );
    }
    assert!(copied.contains("前文 指南"));
    assert!(copied.contains("\n锚点😀 & 尾声\r\n"));
    assert!(copied.contains("脚注 正文🙂"));
    assert_eq!(buffer.text().as_bytes(), MIXED.as_bytes());
    assert!(!buffer.dirty());
}

#[test]
fn persisted_ids_keep_extension_placement_and_all_unrelated_mixed_bytes() {
    let path = Path::new("混合.md");
    let conversion = mochi_core::document_blocks::prepare_conversion(path, MIXED).unwrap();
    assert!(!conversion.written);
    assert_eq!(conversion.source.as_bytes(), MIXED.as_bytes());
    assert_eq!(
        without_identity_lines(&conversion.converted_source),
        without_identity_lines(MIXED)
    );
    let converted = &conversion.converted_source;
    assert!(converted.contains(concat!(
        "<!-- mochi:block block_00000000-0000-4000-8000-000000000102 -->\r\n",
        "<!-- mochi-code-block title=\"示例😀\" collapsed=\"false\" -->\r\n",
        "```rust"
    )));
    assert_eq!(
        conversion.document.find_block(CODE_ID).unwrap().id.as_str(),
        CODE_ID
    );
    assert_eq!(
        conversion
            .document
            .find_block(HEADING_ID)
            .unwrap()
            .id
            .as_str(),
        HEADING_ID
    );

    let saved = conversion.document.save().unwrap();
    assert_eq!(saved.as_bytes(), converted.as_bytes());
    let reopened = mochi_core::document_blocks::document_from_source(path, &saved).unwrap();
    assert_eq!(
        mochi_core::document_blocks::list_blocks(&conversion.document),
        mochi_core::document_blocks::list_blocks(&reopened)
    );
    let snapshot = conversion.document.to_json().unwrap();
    let restored = mochi_blocks::model::Document::from_json(&snapshot).unwrap();
    assert_eq!(restored.source().as_bytes(), converted.as_bytes());
    assert_eq!(
        mochi_core::document_blocks::list_blocks(&restored),
        mochi_core::document_blocks::list_blocks(&reopened)
    );
    let second = mochi_core::document_blocks::prepare_conversion(path, converted).unwrap();
    assert!(!second.changed);
    assert_eq!(second.converted_source.as_bytes(), converted.as_bytes());
}

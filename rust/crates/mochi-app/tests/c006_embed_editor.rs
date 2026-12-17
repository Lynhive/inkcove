//! C-006 纯逻辑验收（macOS integration test，不编 lib 的 cfg(test) 树 → 另属 #34）。
//! 覆盖：extract/rewrap 语义、slide → 全文的块定位、标题条 embed_action 几何。

#![cfg(target_os = "macos")]

use std::path::Path;
use std::os::unix::fs::PermissionsExt;

use mochi_app::platform_macos::embed_editor::{
    extract_embed_source, locate_slide_block, rewrap_embed_source, EmbedEditSession,
};
use mochi_app::platform_macos::state::{Document, EmbedAction, Session};
use mochi_app::platform_macos::{install_runtime, with_runtime, Runtime};
use mochi_app::render::backend::Backend;
use mochi_app::ui::doc_lens::DocLens;
use mochi_app::ui::document::{self, Block, Decoration};
use mochi_app::ui::layout::Rect;

const FIXTURE: &str = include_str!("fixtures/document-html.mc");

fn tab(runtime: &Runtime) -> &mochi_app::platform_macos::tabs::TabState {
    runtime.active_tab().expect("active tab")
}

fn fixture_block() -> (usize, usize, String) {
    let parsed = document::parse_ranged(FIXTURE);
    let block = parsed
        .blocks
        .iter()
        .find(|block| matches!(block.block, Block::Interactive(_)))
        .expect("fixture has a mochi-interactive block");
    (block.start, block.end, FIXTURE[block.start..block.end].to_owned())
}

#[test]
fn extract_fixture_source_strips_fence_and_keeps_inner_html() {
    let (_, _, raw) = fixture_block();
    let (info, inner) = extract_embed_source(&raw);
    assert_eq!(info, "mochi-interactive");
    assert!(inner.starts_with("<!doctype html>"));
    assert!(inner.trim_end().ends_with("</html>"));
    assert!(!inner.contains("```mochi-interactive"));
    assert!(!inner.contains("```"));
}

#[test]
fn rewrap_roundtrip_uses_min_four_backtick_fence_and_respects_info() {
    let (_, _, raw) = fixture_block();
    let (info, inner) = extract_embed_source(&raw);
    let wrapped = rewrap_embed_source(&inner, info, false).unwrap();
    assert!(wrapped.starts_with("````mochi-interactive\n"), "{wrapped:.40}");
    assert!(wrapped.ends_with("\n````"));
    assert_eq!(extract_embed_source(&wrapped), (info, inner.clone()));
}

#[test]
fn rewrap_empty_is_the_i18n_empty_error() {
    let error = rewrap_embed_source("  \n\n", "mochi-interactive", false).unwrap_err();
    assert_eq!(error, mochi_i18n::text("app.document_embeds.empty_error"));
    assert!(!error.is_empty());
}

#[test]
fn rewrap_incomplete_html_gets_mochi_shell_and_meta_height() {
    let wrapped = rewrap_embed_source("<p>hi</p>", "mochi-interactive", false).unwrap();
    assert!(wrapped.contains("<!doctype html>"));
    assert!(wrapped.contains("<meta name=\"mochi-interactive\" content=\"height=200\">"));
    assert!(wrapped.contains("<p>hi</p>"));
    assert!(wrapped.trim_end().ends_with("```"));
}

#[test]
fn rewrap_keeps_html_fence_when_interactive_source_and_lengthens_fence() {
    let body = "<!doctype html><html><head><meta name=\"mochi-interactive\" content=\"height=200\"></head><body>```code````</body></html>";
    let wrapped = rewrap_embed_source(body, "html", false).unwrap();
    assert!(wrapped.starts_with("`````html\n"), "{}", &wrapped[..20]);
    let (info, inner) = extract_embed_source(&wrapped);
    assert_eq!(info, "html");
    assert_eq!(inner, body);
}

#[test]
fn rewrap_crlf_matches_original_newline_style() {
    let (_, _, raw) = fixture_block();
    let (info, inner) = extract_embed_source(&raw);
    let wrapped = rewrap_embed_source(&inner, info, true).unwrap();
    assert!(wrapped.contains("\r\n"));
    assert_eq!(wrapped.matches('\n').count(), wrapped.matches("\r\n").count());
}

#[test]
fn locate_slide_block_finds_the_same_range_without_byte_offset_arithmetic() {
    let slides = mochi_core::markdown_mindmap::split_markdown_slides("t", FIXTURE);
    assert_eq!(slides.len(), 1);
    let slide = &slides[0];
    let parsed = document::parse_ranged(&slide.markdown);
    let block = parsed
        .blocks
        .iter()
        .find(|block| matches!(block.block, Block::Interactive(_)))
        .unwrap();
    let block_text = &slide.markdown[block.start..block.end];
    let range = locate_slide_block(
        FIXTURE,
        slide.byte_offset,
        None,
        block_text,
        0,
    )
    .unwrap();
    assert_eq!(&FIXTURE[range.clone()], block_text);

    // CRLF：按 slide.byte_offset + range 直接加会错位（这就是契约要求原文定位的原因）。
    let crlf = FIXTURE.replace('\n', "\r\n");
    let slides = mochi_core::markdown_mindmap::split_markdown_slides("t", &crlf);
    let slide = &slides[0];
    let parsed = document::parse_ranged(&slide.markdown);
    let block = parsed
        .blocks
        .iter()
        .find(|block| matches!(block.block, Block::Interactive(_)))
        .unwrap();
    let block_text = &slide.markdown[block.start..block.end];
    let naive = slide.byte_offset + block.start;
    assert_ne!(&crlf[naive..naive + block_text.len()], block_text);
    let range = locate_slide_block(&crlf, slide.byte_offset, None, block_text, 0).unwrap();
    assert_eq!(crlf[range.clone()].replace("\r\n", "\n"), block_text);
    assert!(document::parse_ranged(&crlf).blocks.iter().any(|b| {
        b.start == range.start
            && b.end == range.end
            && matches!(b.block, Block::Interactive(_))
    }));
}

#[test]
fn locate_slide_block_survives_trimmed_leading_blank_lines() {
    let source = format!("\n\n\n{FIXTURE}");
    let slides = mochi_core::markdown_mindmap::split_markdown_slides("t", &source);
    let slide = &slides[0];
    let parsed = document::parse_ranged(&slide.markdown);
    let block = parsed
        .blocks
        .iter()
        .find(|block| matches!(block.block, Block::Interactive(_)))
        .unwrap();
    let block_text = &slide.markdown[block.start..block.end];
    let range = locate_slide_block(&source, slide.byte_offset, None, block_text, 0).unwrap();
    assert_eq!(&source[range.clone()], block_text);
    // 原文确实不等于「byte_offset + 块内 range」。
    assert_ne!(slide.byte_offset + block.start, range.start);
}

#[test]
fn locate_slide_block_uses_ordinal_for_duplicate_blocks_and_rejects_mismatch() {
    let (_, _, raw) = fixture_block();
    let source = format!("## 一\n\n{raw}\n\n## 二\n\n{raw}\n");
    let slides = mochi_core::markdown_mindmap::split_markdown_slides("t", &source);
    assert_eq!(slides.len(), 2);
    for (index, slide) in slides.iter().enumerate() {
        let parsed = document::parse_ranged(&slide.markdown);
        let block = parsed
            .blocks
            .iter()
            .find(|block| matches!(block.block, Block::Interactive(_)))
            .unwrap();
        let block_text = &slide.markdown[block.start..block.end];
        let range = locate_slide_block(
            &source,
            slide.byte_offset,
            slides.get(index + 1).map(|next| next.byte_offset),
            block_text,
            0,
        )
        .unwrap();
        assert_eq!(&source[range], block_text);
    }
    let err = locate_slide_block(&source, 0, None, "<html>nope</html>", 0).unwrap_err();
    assert!(err.contains("已变化"));
}

#[test]
fn embed_action_matches_windows_geometry_and_order() {
    let backend = Backend::new().unwrap();
    let doc = Document::from_source(&backend, Path::new("document-html.mc"), FIXTURE.to_owned(), 760.0);
    let line = doc
        .layout
        .lines
        .iter()
        .find(|line| line.decoration == Decoration::Interactive)
        .expect("interactive line");
    let area = Rect::new(0.0, 0.0, 760.0, 900.0);
    let padding_left = mochi_app::ui::editor_preferences::current().padding_left;
    let rect = Rect::from_size(
        area.left + padding_left + line.x,
        area.top + line.y,
        (document::content_width(area) - line.x * 2.0).max(40.0),
        line.height,
    );
    let width = ((rect.width() - 12.0) * 0.5).clamp(1.0, 66.0);
    let select = Rect::new(rect.right - 4.0 - width, rect.top + 4.0, rect.right - 4.0, rect.top + 32.0);
    let source = Rect::new(
        select.left - 4.0 - select.width(),
        select.top,
        select.left - 4.0,
        select.bottom,
    );
    let (block_start, block_end, block_raw) = fixture_block();

    let hit = doc.embed_action(area, 0.0, ((source.left + source.right) * 0.5), ((source.top + source.bottom) * 0.5));
    match hit {
        Some(EmbedAction::Source(range)) => {
            assert_eq!(range, block_start..block_end);
            assert_eq!(&doc.source[range], block_raw);
        }
        _ => panic!("source button did not map to Source(range)"),
    }
    assert!(matches!(
        doc.embed_action(area, 0.0, ((select.left + select.right) * 0.5), ((select.top + select.bottom) * 0.5)),
        Some(EmbedAction::Select(_))
    ));
    let body_center = ((rect.left + rect.right) * 0.5, rect.top + 36.0 + (rect.height() - 36.0) * 0.5);
    match doc.embed_action(area, 0.0, body_center.0, body_center.1) {
        Some(EmbedAction::Run(_, html)) => assert_eq!(&html[..], block_raw_inner(&block_raw).as_str()),
        _ => panic!("inactive body did not map to Run"),
    }
    // 标题条其它位置 → Select（Windows 先 source_button，再 header，再 body）。
    assert!(matches!(
        doc.embed_action(area, 0.0, rect.left + 20.0, rect.top + 10.0),
        Some(EmbedAction::Select(_))
    ));
    // 区域外 → None。
    assert!(doc.embed_action(area, 0.0, -1.0, -1.0).is_none());
}

fn block_raw_inner(raw: &str) -> String {
    let (_, inner) = extract_embed_source(raw);
    inner
}

#[test]
fn paint_embeds_draws_header_buttons_and_body_placeholder() {
    let backend = Backend::new().unwrap();
    let doc = Document::from_source(&backend, Path::new("document-html.mc"), FIXTURE.to_owned(), 760.0);
    let mut list = mochi_app::ui::draw::DrawList::new();
    doc.paint_embeds(&mut list, Rect::new(0.0, 0.0, 760.0, 900.0), 0.0);
    let texts: Vec<String> = list
        .cmds()
        .iter()
        .filter_map(|command| match command {
            mochi_app::ui::draw::DrawCmd::Text { text, .. } => Some(text.clone()),
            mochi_app::ui::draw::DrawCmd::ScaledText { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(texts.iter().any(|text| text == "HTML 演示"));
    assert!(texts.iter().any(|text| text == "源码"));
    assert!(texts.iter().any(|text| text == "选中"));
    assert_eq!(doc.embeds.len(), 1, "auto_activate 应把进入视口的块跑起来");
    assert!(!texts.iter().any(|text| text == "点击运行"), "激活后不画占位");
    doc.embeds.end_frame();
    // 用户点了停止（Pool::stop）之后：body 回到「点击运行」占位。
    let spec = doc.embed_specs.iter().flatten().next().unwrap();
    doc.embeds.stop(&spec.key);
    let mut stopped = mochi_app::ui::draw::DrawList::new();
    doc.paint_embeds(&mut stopped, Rect::new(0.0, 0.0, 760.0, 900.0), 0.0);
    let stopped_texts: Vec<String> = stopped
        .cmds()
        .iter()
        .filter_map(|command| match command {
            mochi_app::ui::draw::DrawCmd::Text { text, .. } => Some(text.clone()),
            mochi_app::ui::draw::DrawCmd::ScaledText { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(stopped_texts.iter().any(|text| text == "点击运行"));
    assert_eq!(doc.embeds.len(), 0, "停止后不自动重跑");
}

/// 真把 Runtime 装进 thread_local：演示页排好版 → 拿到当前 slide 的 Interactive 块范围。
/// 返回的 TempDir 必须活到测试结束（文件还要被 commit 写）。
fn installed_presentation_fixture(
    name: &str,
) -> (tempfile::TempDir, std::path::PathBuf, std::ops::Range<usize>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, FIXTURE).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut runtime = Runtime::new(Session::new().unwrap());
    assert!(runtime.open_path(&path));
    assert!(runtime.set_lens(DocLens::Presentation));
    assert!(runtime.ensure_frame(960.0, 700.0, 1.0));
    let range = {
        let doc = runtime.active_tab().unwrap().slide_docs.get(&0).expect("slide document");
        let block = doc
            .parsed
            .blocks
            .iter()
            .find(|block| matches!(block.block, Block::Interactive(_)))
            .expect("interactive block");
        block.start..block.end
    };
    install_runtime(runtime);
    (dir, path, range)
}

#[test]
fn embed_edit_session_commit_writes_atomically_refreshes_memory_and_keeps_mode() {
    let (dir, path, range) = installed_presentation_fixture("commit.mc");
    let before_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(before_mode, 0o600);

    let (_, _, raw) = fixture_block();
    let (_, inner) = extract_embed_source(&raw);
    let edited = inner.replace("'窗口和 '", "'窗口和= '");
    assert_ne!(edited, inner);

    let session = EmbedEditSession::capture(true, range).expect("capture snapshot");
    session.commit(&edited).expect("commit edited source");

    // 盘上：改到了嵌块 body 里，权限位保持；staging 同名临时文件不残留。
    let disk = std::fs::read_to_string(&path).unwrap();
    assert!(disk.contains("窗口和= "));
    assert!(disk.contains("mochi-interactive"));
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "no leftover staging file"
    );

    // 内存：文档 / slides 更新；slide_docs 作废、dirty；页号保持；再画一帧是新 DOM。
    let (source_changed, slides, dirty, cleared, index) = with_runtime(|runtime| {
        (
            runtime
                .active_tab()
                .is_some_and(|tab| tab.document.source.contains("窗口和= ")),
            runtime.active_tab().unwrap().slides.len(),
            runtime.dirty,
            runtime.active_tab().unwrap().slide_docs.is_empty(),
            runtime.active_tab().unwrap().slide_index,
        )
    });
    assert!(source_changed);
    assert_eq!(slides, 1);
    assert!(dirty);
    assert!(cleared, "slide_docs must be invalidated after a save");
    assert_eq!(index, 0);

    let text = with_runtime(|runtime| {
        assert!(runtime.ensure_frame(960.0, 700.0, 1.0));
        let doc = runtime.active_tab().unwrap().slide_docs.get(&0).expect("rebuilt slide document");
        dom_text_of(doc)
    });
    assert!(text.contains("窗口和= 2"), "rebuilt DOM: {text}");
}

fn dom_text_of(doc: &Document) -> String {
    let mut text = String::new();
    for spec in doc.embed_specs.iter().flatten() {
        if let Some(state) = doc.embeds.get(&spec.key) {
            text.push_str(&state.dom().text_content());
        }
    }
    text
}

#[test]
fn embed_edit_session_commit_rejects_empty_text_without_touching_disk() {
    let (_dir, path, range) = installed_presentation_fixture("empty.mc");
    let before = std::fs::read_to_string(&path).unwrap();
    let session = EmbedEditSession::capture(true, range).expect("capture snapshot");
    let error = session.commit(" \n\n").unwrap_err();
    assert_eq!(error, mochi_i18n::text("app.document_embeds.empty_error"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    let source = with_runtime(|runtime| {
        runtime
            .active_tab()
            .map(|tab| tab.document.source.clone())
            .unwrap_or_default()
    });
    assert_eq!(source, FIXTURE);
}

#[test]
fn embed_edit_session_commit_refuses_when_disk_changed_after_capture() {
    let (_dir, path, range) = installed_presentation_fixture("conflict-disk.mc");
    let session = EmbedEditSession::capture(true, range).expect("capture snapshot");
    let external = format!("{FIXTURE}\n外部修改\n");
    std::fs::write(&path, &external).unwrap();

    let (_, _, raw) = fixture_block();
    let (_, inner) = extract_embed_source(&raw);
    let error = session.commit(&inner).unwrap_err();
    assert!(error.contains("文档已变化"), "error: {error}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), external);
    let source = with_runtime(|runtime| {
        runtime
            .active_tab()
            .map(|tab| tab.document.source.clone())
            .unwrap_or_default()
    });
    assert_eq!(source, FIXTURE, "in-memory source must stay on the old snapshot");
}

#[test]
fn embed_edit_session_commit_refuses_when_memory_changed_after_capture() {
    let (_dir, path, range) = installed_presentation_fixture("conflict-memory.mc");
    let before = std::fs::read_to_string(&path).unwrap();
    let session = EmbedEditSession::capture(true, range).expect("capture snapshot");
    with_runtime(|runtime| {
        runtime.active_tab_mut().unwrap().document.source.push_str("\n内存里变了\n");
    });

    let (_, _, raw) = fixture_block();
    let (_, inner) = extract_embed_source(&raw);
    let error = session.commit(&inner).unwrap_err();
    assert!(error.contains("文档已变化"), "error: {error}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

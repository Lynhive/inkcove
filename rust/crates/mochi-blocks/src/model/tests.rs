use super::*;

#[test]
fn inline_formula_inside_prose_remains_part_of_the_paragraph() {
    let document = Document::import("doc.md", "正文 $x + y$ 继续").unwrap();
    assert_eq!(document.blocks().len(), 1);
    assert!(matches!(document.blocks()[0].kind, BlockKind::Paragraph));
}

fn id(number: &str) -> BlockId {
    BlockId::parse(format!("block_00000000-0000-4000-8000-{number:0>12}")).unwrap()
}

#[test]
fn id_validation_and_random_generation_are_explicit() {
    assert!(BlockId::parse("block_00000000-0000-4000-8000-000000000001").is_ok());
    assert!(BlockId::parse("block_not-an-id").is_err());
    let generated = BlockId::generate().unwrap();
    assert!(generated.as_str().starts_with("block_"));
    assert!(BlockId::parse(generated.as_str()).is_ok());
    assert!(serde_json::from_str::<BlockId>("\"block_bad\"").is_err());
}

#[test]
fn direct_document_serde_round_trip_validates_source_metadata() {
    let document = Document::import("doc", "one\n\ntwo\n").unwrap();
    let encoded = serde_json::to_string(&document).unwrap();
    let restored: Document = serde_json::from_str(&encoded).unwrap();
    assert_eq!(restored, document);

    let mut forged: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    forged["blocks"][0]["content"] = serde_json::Value::String("forged".into());
    assert!(serde_json::from_value::<Document>(forged).is_err());
}

#[test]
fn import_save_reopen_preserves_ids_and_unmodified_source() {
    let source = "# 标题\r\n\r\n同一段\r\n\r\n同一段\r\n";
    let document = Document::import("doc", source).unwrap();
    assert_eq!(document.source(), source);
    assert_eq!(document.blocks().len(), 3);
    let saved = document.save().unwrap();
    assert!(saved.contains("<!-- mochi:block block_"));
    assert!(saved.contains("\r\n"));
    let reopened = Document::import("doc", saved).unwrap();
    assert_eq!(
        document
            .blocks()
            .iter()
            .map(|block| block.id.clone())
            .collect::<Vec<_>>(),
        reopened
            .blocks()
            .iter()
            .map(|block| block.id.clone())
            .collect::<Vec<_>>()
    );
}

#[test]
fn editing_unmarked_document_preserves_unrelated_in_memory_ids() {
    let document = Document::import("doc", "first\n\nsecond\n").unwrap();
    let first = document.blocks()[0].id.clone();
    let second = document.blocks()[1].id.clone();
    let edited = document.replace_block(&first, "first", "changed").unwrap();
    assert_eq!(edited.find_block(&first).unwrap().content, "changed");
    assert_eq!(edited.find_block(&second).unwrap().content, "second");
    assert_eq!(
        edited
            .blocks()
            .iter()
            .map(|block| &block.id)
            .collect::<Vec<_>>(),
        vec![&first, &second]
    );
    assert!(edited.has_persisted_ids());
}

#[test]
fn replacement_rejects_unclosed_fence_that_would_swallow_neighbor() {
    let first = id("000000000011");
    let second = id("000000000012");
    let source =
        format!("<!-- mochi:block {first} -->\n原块\n\n<!-- mochi:block {second} -->\n邻块\n");
    let document = Document::import("doc", source).unwrap();
    let error = document
        .replace_block(&first, "原块", "```rust\n未闭合")
        .unwrap_err()
        .to_string();
    assert!(error.contains("unrelated block") || error.contains("boundary"));
    assert_eq!(document.find_block(&second).unwrap().content, "邻块");
}

#[test]
fn replacement_rejects_unclosed_html_that_would_swallow_neighbor() {
    let first = id("000000000013");
    let second = id("000000000014");
    let source =
        format!("<!-- mochi:block {first} -->\n原块\n\n<!-- mochi:block {second} -->\n邻块\n");
    let document = Document::import("doc", source).unwrap();
    let error = document
        .replace_block(&first, "原块", "<script>\n未闭合")
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("unrelated block")
            || error.contains("boundary")
            || error.contains("multiple block markers")
    );
    assert_eq!(document.find_block(&second).unwrap().content, "邻块");
}

#[test]
fn explicit_marker_is_stable_through_move_and_edit() {
    let first = id("000000000001");
    let second = id("000000000002");
    let source =
        format!("<!-- mochi:block {first} -->\n第一段\n\n<!-- mochi:block {second} -->\n第二段\n");
    let _document = Document::import("doc", source).unwrap();
    let moved =
        format!("<!-- mochi:block {second} -->\n第二段\n\n<!-- mochi:block {first} -->\n第一段\n");
    let reopened = Document::import("doc", moved).unwrap();
    assert_eq!(reopened.blocks()[0].id, second);
    assert_eq!(reopened.blocks()[1].id, first);
    let edited = reopened
        .replace_block(&first, "第一段", "第一段（修改）")
        .unwrap();
    assert_eq!(
        edited.find_block(first.as_str()).unwrap().content,
        "第一段（修改）"
    );
}

#[test]
fn duplicate_paragraphs_get_distinct_random_ids() {
    let document = Document::import("doc", "重复\n\n重复\n").unwrap();
    assert_ne!(document.blocks()[0].id, document.blocks()[1].id);
}

#[test]
fn parses_todos_nested_items_fences_tables_and_formula_as_whole_blocks() {
    let source = "# H\n\n- [ ] todo\n  - [x] nested\n\n```rust\n<!-- mochi:block block_bad -->\nlet x = 1;\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n$$x + y$$\n";
    let document = Document::import("doc", source).unwrap();
    assert!(document
        .blocks()
        .iter()
        .any(|block| matches!(block.kind, BlockKind::Heading { .. })));
    assert_eq!(
        document
            .blocks()
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::Todo { .. }))
            .count(),
        2
    );
    assert!(document
        .blocks()
        .iter()
        .any(|block| matches!(block.kind, BlockKind::FencedCode { .. })));
    assert!(document
        .blocks()
        .iter()
        .any(|block| matches!(block.kind, BlockKind::Table)));
    assert!(document
        .blocks()
        .iter()
        .any(|block| matches!(block.kind, BlockKind::Formula { display: true })));
    let code = document
        .blocks()
        .iter()
        .find(|block| matches!(block.kind, BlockKind::FencedCode { .. }))
        .unwrap();
    assert!(code.marker_span.is_none());
}

#[test]
fn nested_list_blocks_keep_code_table_and_rule_units() {
    let source = "- item\n\n  ```rust\n  let x = 1;\n  ```\n\n  | a | b |\n  |---|---|\n  | 1 | 2 |\n\n  ---\n";
    let document = Document::import("doc", source).unwrap();
    assert!(document
        .blocks()
        .iter()
        .any(|block| matches!(block.kind, BlockKind::ListItem)));
    assert!(document
        .blocks()
        .iter()
        .any(|block| matches!(block.kind, BlockKind::FencedCode { .. })));
    assert!(document
        .blocks()
        .iter()
        .any(|block| matches!(block.kind, BlockKind::Table)));
    assert!(document
        .blocks()
        .iter()
        .any(|block| matches!(block.kind, BlockKind::ThematicBreak)));
    let saved = document.save().unwrap();
    let reopened = Document::import("doc", saved).unwrap();
    assert_eq!(document.blocks().len(), reopened.blocks().len());
    for (before, after) in document.blocks().iter().zip(reopened.blocks()) {
        assert_eq!(before.id, after.id);
        assert_eq!(before.kind, after.kind);
        assert_eq!(before.content, after.content);
    }
}

#[test]
fn html_blocks_and_thematic_breaks_are_addressable_without_rewriting_source() {
    let source = "<table>\n<tr><td>中文🙂</td></tr>\n</table>\n\n---\n\n之后\n";
    let document = Document::import("doc", source).unwrap();
    assert!(document
        .blocks()
        .iter()
        .any(|block| matches!(block.kind, BlockKind::Html)));
    assert!(document
        .blocks()
        .iter()
        .any(|block| matches!(block.kind, BlockKind::ThematicBreak)));
    let saved = document.save().unwrap();
    let reopened = Document::import("doc", saved).unwrap();
    assert_eq!(document.blocks().len(), reopened.blocks().len());
    for (before, after) in document.blocks().iter().zip(reopened.blocks()) {
        assert_eq!(before.id, after.id);
        assert_eq!(before.kind, after.kind);
        assert_eq!(before.content, after.content);
    }
}

#[test]
fn invalid_and_duplicate_markers_are_errors_but_code_markers_are_ignored() {
    assert!(Document::import("doc", "<!-- mochi:block block_bad -->\n# heading").is_err());
    let duplicate = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->\na\n\n<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->\nb";
    assert!(Document::import("doc", duplicate).is_err());
    let code = "```\n<!-- mochi:block block_bad -->\n```\n\ntext";
    assert!(Document::import("doc", code).is_ok());
}

#[test]
fn replacement_requires_exact_before_and_explicit_split() {
    let document = Document::import("doc", "old\n\nother\n").unwrap();
    let first = document.blocks()[0].id.clone();
    assert!(document.replace_block(&first, "changed", "new").is_err());
    let split = document
        .replace_block_with_strategy(
            &first,
            "old",
            "one\n\ntwo",
            ReplacementStrategy::Split { keep_id_at: 1 },
        )
        .unwrap();
    assert_eq!(
        split
            .blocks()
            .iter()
            .filter(|block| block.id == first)
            .count(),
        1
    );
    assert_eq!(split.find_block(&first).unwrap().content, "two");
    assert!(document.replace_block(&first, "old", "one\n\ntwo").is_err());
}

#[test]
fn merge_is_explicit_and_rejects_nested_overlap() {
    let document = Document::import("doc", "a\n\nb\n\nc\n").unwrap();
    let ids = document
        .blocks()
        .iter()
        .map(|block| block.id.clone())
        .collect::<Vec<_>>();
    let before = document
        .blocks()
        .iter()
        .take(2)
        .map(|block| block.content.clone())
        .collect::<Vec<_>>();
    let merged = document
        .merge_blocks(&ids[..2], &before, "a and b")
        .unwrap();
    assert_eq!(merged.find_block(&ids[0]).unwrap().content, "a and b");
    assert!(merged.find_block(&ids[1]).is_err());
}

#[test]
fn references_are_masked_in_code_and_resolved_across_documents() {
    let target = id("000000000009");
    let source = format!("<!-- mochi:block {target} -->\ntarget\n\n```\n[[{target}]]\n```\n");
    let target_doc = Document::import("target", source).unwrap();
    let source_doc = Document::import("source", format!("text [[{target}]]\n")).unwrap();
    let mut index = DocumentIndex::new();
    index.insert(target_doc);
    index.insert(source_doc);
    let matches = index.references_to(&target);
    assert_eq!(matches.len(), 1);
    assert_eq!(index.resolve(&target).unwrap().document_id, "target");
}

#[test]
fn chinese_emoji_and_crlf_ranges_are_valid_utf8_boundaries() {
    let document = Document::import("doc", "😀 中文\r\n\r\n第二段\r\n").unwrap();
    for block in document.blocks() {
        assert!(
            document.source[block.source_span.start..block.source_span.end].is_char_boundary(0)
        );
        assert!(document.source.is_char_boundary(block.source_span.start));
        assert!(document.source.is_char_boundary(block.source_span.end));
    }
    let saved = document.save().unwrap();
    assert!(saved.contains("\r\n"));
}

#[test]
fn persisting_nested_items_keeps_every_item_addressable() {
    let document = Document::import("doc", "- parent\r\n  - child\r\n").unwrap();
    let item_count = document
        .blocks()
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::ListItem))
        .count();
    assert_eq!(item_count, 2);
    let saved = document.try_render_with_ids();
    let saved = saved.unwrap();
    let reopened = Document::import("doc", saved).unwrap();
    assert_eq!(
        reopened
            .blocks()
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::ListItem))
            .count(),
        2
    );
    assert!(reopened
        .blocks()
        .iter()
        .all(|block| block.marker_span.is_some()));
}

#[test]
fn complex_markdown_save_round_trip_keeps_kind_content_and_non_marker_bytes() {
    let corpus = [
        "# 标题🙂\r\n\r\n段落一 [[block_00000000-0000-4000-8000-000000000001]]\r\n\r\n- [ ] 待办\r\n  - [x] 嵌套🙂\r\n\r\n```rust\r\n// <!-- mochi:block block_bad -->\r\nlet value = \"[[block_bad]]\";\r\n```\r\n\r\n| 列一 | 列二 |\r\n| :--- | ---: |\r\n| 中文 | emoji🙂 |\r\n\r\n$$x + y = z$$\r\n",
        "前言\n\n标题\n===\n\n> 引用段落\n> 第二行\n\nHTML 前\n\n<div>块内容</div>\n\n- alpha\n- beta\n",
        "重复段落\n\n重复段落\n\n<!-- ordinary comment -->\n末尾\n",
    ];
    for source in corpus {
        let original = Document::import("corpus", source).unwrap();
        let saved = original.save().unwrap();
        let reopened = Document::import("corpus", saved.clone()).unwrap();
        assert_eq!(
            original.blocks.len(),
            reopened.blocks.len(),
            "source: {source:?}"
        );
        for (before, after) in original.blocks.iter().zip(&reopened.blocks) {
            assert_eq!(before.id, after.id, "source: {source:?}");
            assert_eq!(before.kind, after.kind, "source: {source:?}");
            assert_eq!(before.content, after.content, "source: {source:?}");
        }
        assert_eq!(remove_persisted_marker_lines(&saved), source);
    }
}

fn remove_persisted_marker_lines(source: &str) -> String {
    let markers = scan_markers(source).unwrap();
    let mut spans = markers
        .iter()
        .map(|marker| {
            let line =
                source[marker.line_span.start..marker.line_span.end].trim_end_matches(['\r', '\n']);
            if line.trim() == marker.raw {
                marker.line_span
            } else {
                marker.span
            }
        })
        .collect::<Vec<_>>();
    spans.sort_by_key(|span| span.start);
    let mut output = String::new();
    let mut cursor = 0;
    for span in spans {
        output.push_str(&source[cursor..span.start]);
        cursor = span.end;
    }
    output.push_str(&source[cursor..]);
    output
}

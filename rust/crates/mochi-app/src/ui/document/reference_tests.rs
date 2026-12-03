use super::*;
use crate::ui::{live, rich, text};

fn shown(runs: &[text::Run]) -> String {
    runs.iter().map(|run| run.text.as_str()).collect()
}

#[test]
fn references_resolve_all_forms_case_spaces_and_nested_inline_labels() {
    let source = "[full **中文😀**][  LaBeL ] [label][] [label] [missing] [label](inline)\n\n[label]: <https://example.test/a?x=1&amp;y=2> \"title\"\n";
    let context = text::ReferenceContext::new(source);
    let line = source.lines().next().unwrap();
    let parsed = text::parse_inline_document_with_references(line, &context);
    assert_eq!(
        shown(
            &parsed
                .spans
                .iter()
                .map(|span| span.run.clone())
                .collect::<Vec<_>>()
        ),
        "full 中文😀 label label [missing] label"
    );
    assert_eq!(parsed.links.len(), 4);
    assert!(parsed.links[..3]
        .iter()
        .all(|link| link.target == "https://example.test/a?x=1&y=2"));
    assert_eq!(parsed.links[3].target, "inline");
    let bold = parsed
        .spans
        .iter()
        .find(|span| span.run.text == "中文😀")
        .unwrap();
    assert!(bold.run.emphasis.is_link());
    assert_eq!(&line[bold.source.clone()], "中文😀");
    let link = &parsed.links[0];
    for offset in link.start..link.end {
        assert_eq!(
            text::link_at_with_references(line, offset, &context)
                .unwrap()
                .target,
            "https://example.test/a?x=1&y=2"
        );
    }
}

#[test]
fn reference_wrappers_keep_editable_label_ranges_and_hide_definitions() {
    let source = "前 [中文😀][r] 后\r\n\r\n[r]: https://example.test/first \"title\"\r\n[r]: https://example.test/second\r\n";
    let parsed = parse_ranged(source);
    assert!(parsed.blocks.iter().all(
        |block| !matches!(&block.block, Block::Paragraph(value) if value.contains("https://"))
    ));
    let block = &parsed.blocks[0];
    let map = rich::Mapping::block(block, source);
    let units = map.units.iter().collect::<Vec<_>>();
    assert_eq!(
        units
            .iter()
            .map(|unit| unit.text.as_str())
            .collect::<String>(),
        "前 中文😀 后"
    );
    let label = source.find("中文😀").unwrap();
    let unit = units.iter().find(|unit| unit.text == "中").unwrap();
    assert_eq!(unit.source, label..label + "中".len());
    let context = text::ReferenceContext::new(source);
    assert_eq!(
        text::link_at_with_references(source.lines().next().unwrap(), label, &context)
            .unwrap()
            .target,
        "https://example.test/first"
    );
}

#[test]
fn literal_references_stay_literal_and_definitions_ignore_protected_regions() {
    let source = concat!(
        "---\n[x]: yaml\n---\n",
        "[x] [y] [z] [good] ` [good] ` \\[good] [^good]\n\n",
        "```md\n[y]: fence\n```\n",
        "<!--\n[z]: comment\n-->\n",
        "[good]: https://example.test/good\n",
    );
    let context = text::ReferenceContext::new(source);
    let line = source.lines().nth(3).unwrap();
    let parsed = text::parse_inline_document_with_references(line, &context);
    assert_eq!(parsed.links.len(), 1);
    assert_eq!(parsed.links[0].target, "https://example.test/good");
    assert!(shown(
        &parsed
            .spans
            .iter()
            .map(|span| span.run.clone())
            .collect::<Vec<_>>()
    )
    .starts_with("[x] [y] [z] good"));
}

#[test]
fn definition_changes_invalidate_unchanged_line_layout_and_mapping_caches() {
    let before = "[label]\n\n[label]: https://example.test/first\n";
    let after = "[label]\n\n[other]: https://example.test/second\n";
    let mut cache = LayoutCache::default();
    let mut mappings = live::MappingCache::default();
    let first = live::layout_cached(
        before,
        parse_ranged(before),
        None,
        100.0,
        &|_| None,
        &mut cache,
        &mut mappings,
    );
    assert_eq!(shown(&first.layout.lines[0].runs), "label");
    assert_eq!(
        first
            .mapping(0)
            .units
            .iter()
            .map(|unit| unit.text.as_str())
            .collect::<String>(),
        "label"
    );
    let next = live::layout_cached(
        after,
        parse_ranged(after),
        None,
        100.0,
        &|_| None,
        &mut cache,
        &mut mappings,
    );
    assert_eq!(shown(&next.layout.lines[0].runs), "[label]");
    assert_eq!(
        next.mapping(0)
            .units
            .iter()
            .map(|unit| unit.text.as_str())
            .collect::<String>(),
        "[label]"
    );
}

#[test]
fn reference_heading_uses_visible_label_in_outline_and_source_mapping() {
    let source = "# [Guide **title**][r]\n\n[r]: https://example.test/guide\n";
    let document = live::layout(source, None, 300.0, &|_| None);
    assert_eq!(document.layout.headings[0].text, "Guide title");
    assert_eq!(
        document
            .mapping(0)
            .units
            .iter()
            .map(|unit| unit.text.as_str())
            .collect::<String>(),
        "Guide title"
    );
}

#[test]
fn reference_context_survives_inline_rebase_and_rejects_definition_continuations() {
    let before = "[id] text\n\n[id]: /target\n";
    let after = "[id] longer text\n\n[id]: /target\n";
    let mut document = live::layout(before, None, 300.0, &|_| None);
    assert!(document.update_inline(after, 300.0));
    assert_eq!(document.parsed, parse_ranged(after));
    assert_eq!(shown(&document.layout.lines[0].runs), "id longer text");

    let before = "[id]: /target\nplain\n";
    let after = "[id]: /target\n\"new title\"\n";
    let mut document = live::layout(before, None, 300.0, &|_| None);
    assert!(!document.update_inline(after, 300.0));
}

use super::*;

#[test]
fn footnote_labels_own_their_exact_source_bytes_and_remain_atomic() {
    let source = "前🙂 **[^标😀]**[^next] 后";
    let spans = parse_inline_spans(source);
    let notes = spans
        .iter()
        .filter(|span| span.run.emphasis == Emphasis::Footnote)
        .collect::<Vec<_>>();
    assert_eq!(notes.len(), 2);
    for (span, raw, label) in [(notes[0], "[^标😀]", "标😀"), (notes[1], "[^next]", "next")] {
        assert_eq!(&source[span.source.clone()], raw);
        assert_eq!((span.start, span.end), (span.source.start, span.source.end));
        assert_eq!(span.run.text, label);
        assert!(span.run.emphasis.is_inline_atom());
        assert_eq!(visible_len(&span.run), 1);
    }
    assert!(scan_links(source).is_empty());
}

#[test]
fn footnote_markers_stay_literal_in_code_escapes_and_malformed_labels() {
    for source in [r"`[^id]`", r"\[^id]", "[^]", "[^two words]", "[^open"] {
        assert!(
            parse_inline(source)
                .iter()
                .all(|run| run.emphasis != Emphasis::Footnote),
            "{source}"
        );
    }
    let definition = "   [^中😀]:\t body  ";
    assert_eq!(
        footnotes::definition(definition),
        Some(("中😀", definition.find("body").unwrap()))
    );
    assert!(footnotes::definition("    [^id]: body").is_none());
}

#[test]
fn narrow_wrapping_keeps_adjacent_footnote_atoms_separate() {
    let runs = parse_inline("中[^long😀][^二]文");
    let lines = wrap_runs(&runs, TextStyle::Document, 55.0);
    let notes = lines
        .iter()
        .flatten()
        .filter(|run| run.emphasis == Emphasis::Footnote)
        .map(|run| run.text.as_str())
        .collect::<Vec<_>>();
    assert_eq!(notes, ["long😀", "二"]);
}

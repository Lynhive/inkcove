use super::*;
#[test]
fn closing_a_document_releases_layout_without_discarding_an_open_tabs_cache() {
    let path = Path::new("notes/closed.md");
    let other = Path::new("notes/open.md");
    let source = "# 标题\n\n保留 **中文🙂** 以及链接 [Mochi](https://example.com)。\n";
    let mut pane = DocPane::default();
    pane.set_code_document(path);
    pane.set_base_dir(path.parent());
    pane.ensure(
        Rect::from_size(0.0, 0.0, 700.0, 500.0),
        Some(0),
        Some(source),
        None,
    );
    pane.table_offsets
        .entry(path.to_path_buf())
        .or_default()
        .insert(0, 12.0);
    pane.table_widths
        .entry(path.to_path_buf())
        .or_default()
        .insert(0, vec![180.0, 220.0]);
    pane.table_offsets
        .entry(other.to_path_buf())
        .or_default()
        .insert(0, 24.0);
    let key = pane.key;
    let lines = pane.live.layout.lines.as_ptr();
    pane.retain_open_documents(&[path, other]);
    assert_eq!(pane.key, key);
    assert_eq!(pane.live.layout.lines.as_ptr(), lines);
    assert!(!pane.live.parsed.blocks.is_empty());
    pane.retain_open_documents(&[other]);
    assert!(pane.live.parsed.blocks.is_empty());
    assert!(pane.live.layout.lines.is_empty());
    assert!(pane.key.is_none());
    assert!(pane.code_document.as_os_str().is_empty());
    assert!(!pane.table_offsets.contains_key(path));
    assert!(!pane.table_widths.contains_key(path));
    assert_eq!(pane.table_offsets[other][&0], 24.0);
}

#[test]
fn markdown_table_column_drag_geometry_survives_relayout_and_updates_cells() {
    let source = "| A | B |\n| --- | --- |\n| one | two |\n";
    let path = Path::new("notes/table.md");
    let area = Rect::from_size(20.0, 30.0, 640.0, 500.0);
    let mut pane = DocPane::default();
    pane.set_code_document(path);
    pane.hide_title(true);
    pane.set_table_widths(0, vec![210.0, 330.0]);
    pane.ensure(area, Some(0), Some(source), None);
    let handles = pane.table_column_handles(area, 0.0);
    assert_eq!(handles.len(), 2);
    assert_eq!(handles[0].1, 0);
    assert_eq!(handles[1].1, 1);
    let cells = pane.table_cells(area, source, 0.0);
    assert_eq!(cells.len(), 4);
    assert!((cells[0].rect.width() - 210.0).abs() < 0.1);
    assert!((cells[1].rect.width() - 330.0).abs() < 0.1);
    pane.invalidate();
    pane.ensure(area, Some(0), Some(source), None);
    assert!((pane.table_cells(area, source, 0.0)[0].rect.width() - 210.0).abs() < 0.1);
}

#[test]
fn wrapped_table_cells_keep_source_ranges_and_scroll_geometry_after_column_resize() {
    let long = "甲乙丙丁戊己庚辛壬癸".repeat(4);
    let source = format!("| A | B |\n| --- | --- |\n| {long} | value |\n| next | last |\n");
    let prefs = crate::ui::editor_preferences::current();
    let area = Rect::from_size(
        20.0,
        30.0,
        250.0 + prefs.padding_left + prefs.padding_right,
        1000.0,
    );
    let mut pane = DocPane::default();
    pane.set_table_widths(0, vec![72.0, 300.0]);
    pane.ensure(area, Some(0), Some(&source), None);
    let before = pane.table_cells(area, &source, 0.0);
    assert_eq!(before.len(), 6);
    assert!(before[2].rect.height() > before[0].rect.height());
    assert_eq!(before[2].rect.height(), before[3].rect.height());
    assert_eq!(before[4].rect.top, before[2].rect.bottom);
    assert_eq!(&source[before[2].range.clone()], long);
    assert_eq!(&source[before[4].range.clone()], "next");
    let handles = pane.table_column_handles(area, 0.0);
    assert_eq!(handles[0].2.bottom, before[4].rect.bottom);
    let scrollbar = pane.table_scrollbars(area, 0.0).remove(0);
    assert_eq!(scrollbar.1.top, before[4].rect.bottom + 3.0);
    assert_eq!(scrollbar.3, 122.0);
    pane.set_table_scroll(0, 45.0);
    pane.ensure(area, Some(0), Some(&source), None);
    let scrolled = pane.table_cells(area, &source, 0.0);
    assert_eq!(
        scrolled[2].unclipped_rect.left,
        before[2].unclipped_rect.left - 45.0
    );
    assert_eq!(scrolled[2].rect.left, before[2].rect.left);
    assert_eq!(scrolled[2].rect.height(), before[2].rect.height());
    assert_eq!(scrolled[4].range, before[4].range);
    pane.set_table_widths(0, vec![300.0, 72.0]);
    pane.ensure(area, Some(0), Some(&source), None);
    let wider = pane.table_cells(area, &source, 0.0);
    assert!(wider[2].rect.height() < before[2].rect.height());
    assert_eq!(wider[4].rect.top, wider[2].rect.bottom);
}

#[test]
fn table_cell_preview_grows_the_entire_row_and_cancel_restores_the_document() {
    let source = "| A | B |\n| --- | --- |\n| one | two |\n| next | last |\n\n# after\n";
    let area = Rect::from_size(20.0, 30.0, 420.0, 1000.0);
    let mut pane = DocPane::default();
    pane.set_table_widths(0, vec![100.0, 220.0]);
    pane.ensure(area, Some(0), Some(source), None);
    let baseline = pane.live.layout.clone();
    let cells = pane.table_cells(area, source, 0.0);
    let range = cells[2].range.clone();
    let preview = "甲乙丙丁戊己庚辛壬癸".repeat(5);
    pane.preview_table_cell(Some((range.clone(), &preview)));
    let grown = pane.table_cells(area, source, 0.0);
    let delta = pane.live.layout.height - baseline.height;
    assert!(delta > 0.0);
    assert_eq!(grown[2].rect.height(), grown[3].rect.height());
    assert_eq!(grown[4].rect.top, cells[4].rect.top + delta);
    assert_eq!(
        pane.live.layout.headings[0].y,
        baseline.headings[0].y + delta
    );
    assert_eq!(grown[2].range, range);
    assert_eq!(pane.display_source(), source);
    pane.preview_table_cell(Some((range, &preview)));
    assert_eq!(pane.live.layout.height, baseline.height + delta);
    pane.preview_table_cell(None);
    assert_eq!(pane.live.layout.lines.len(), baseline.lines.len());
    for (got, base) in pane.live.layout.lines.iter().zip(&baseline.lines) {
        assert!(
            (got.y - base.y).abs() < 1e-3,
            "got.y={} base.y={}",
            got.y,
            base.y
        );
        assert!((got.height - base.height).abs() < 1e-3);
        assert_eq!(got.runs, base.runs);
        assert_eq!(got.table_cells, base.table_cells);
    }
    assert_eq!(pane.live.layout.headings.len(), baseline.headings.len());
    for (got, base) in pane.live.layout.headings.iter().zip(&baseline.headings) {
        assert!((got.y - base.y).abs() < 1e-3);
        assert_eq!(got.text, base.text);
    }
    assert!((pane.live.layout.height - baseline.height).abs() < 1e-3);
    assert_eq!(pane.display_source(), source);
}

#[test]
fn progressive_table_layout_uses_saved_widths_and_matches_complete_layout() {
    let long = "甲乙丙丁戊己庚辛壬癸".repeat(8);
    let source =
        format!("| A | B |\n| --- | --- |\n| {long} | value |\n| next | last |\n\n# after\n\ntail");
    let area = Rect::from_size(0.0, 0.0, 500.0, 700.0);
    let mut full = DocPane::default();
    full.set_table_widths(0, vec![80.0, 320.0]);
    full.ensure(area, Some(0), Some(&source), None);
    let mut progressive = DocPane::default();
    progressive.set_progressive(true);
    progressive.set_table_widths(0, vec![80.0, 320.0]);
    progressive.ensure(area, Some(0), Some(&source), None);
    let mut steps = 0;
    while progressive.is_loading() {
        progressive.advance_loading(area);
        steps += 1;
        assert!(steps < 100);
    }
    assert_eq!(progressive.live.layout.lines, full.live.layout.lines);
    assert_eq!(progressive.live.layout.headings, full.live.layout.headings);
    assert_eq!(progressive.live.layout.height, full.live.layout.height);
    assert_eq!(
        progressive.live.layout.table_widths,
        full.live.layout.table_widths
    );
}

#[test]
fn card_hit_testing_respects_bounds_scroll_and_source_editing() {
    let url = "inkcove://ai-locate?session=s&message=m&title=%E6%A0%87%E9%A2%98&snippet=hello";
    let source = format!("# 前文\n\n{url}\n");
    let area = Rect::from_size(10.0, 20.0, 500.0, 600.0);
    let mut pane = DocPane::default();
    pane.hide_title(true);
    pane.ensure(area, Some(0), Some(&source), None);
    let line = pane
        .live
        .layout
        .lines
        .iter()
        .find(|l| matches!(l.decoration, document::Decoration::AiLocator))
        .unwrap();
    let x = area.left + crate::ui::editor_preferences::current().padding_left + 8.0;
    let y = area.top + line.y + 15.0;
    assert_eq!(pane.link_at(area, &source, 0.0, x, y).as_deref(), Some(url));
    assert!(pane
        .link_at(area, &source, 0.0, x, area.top + line.y - 1.0)
        .is_none());
    assert!(pane.link_at(area, &source, 1000.0, x, y).is_none());
    pane.invalidate();
    pane.ensure(
        area,
        Some(0),
        Some(&source),
        Some(source.find(url).unwrap()),
    );
    assert_eq!(pane.link_at(area, &source, 0.0, x, y).as_deref(), Some(url));
}

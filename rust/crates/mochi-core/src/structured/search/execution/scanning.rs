use super::*;

pub(super) fn scan_expression_candidate(
    candidate: &FtsCandidate,
    compiled: &CompiledQuery,
    options: &SearchOptions,
    workspace: &Path,
    ocr_snapshot: Option<&crate::image_ocr::OcrWorkspaceSnapshot>,
    now: i64,
) -> Option<SearchFileGroup> {
    let meta = std::fs::metadata(&candidate.path).ok()?;
    if !meta.is_file() || meta.len() > crate::search::MAX_FILE_SIZE {
        return None;
    }
    let rel_path = relative_path(workspace, candidate);
    let file_name = Path::new(&candidate.path)
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| candidate.title.clone());
    let tri = prefilter(
        &compiled.root,
        &file_name,
        &candidate.title,
        &rel_path,
        options.case_sensitive,
    );
    if tri == Tri::No {
        return None;
    }

    let title_score = crate::search::score_title(
        &candidate.title,
        &compiled.ranking_terms,
        options.case_sensitive,
    );
    if !compiled.content_dependent && tri == Tri::Yes {
        let mtime_ms = effective_mtime(candidate, &meta);
        let score = crate::search::normalize_rank(candidate.rank)
            + title_score
            + crate::search::score_path(&rel_path, &compiled.ranking_terms, options.case_sensitive)
            + crate::search::score_recency(mtime_ms, now);
        let line = SearchResultLine {
            id: format!("{}:1:0", candidate.path),
            path: candidate.path.clone(),
            line: 1,
            content: candidate.title.clone(),
            score: 0.0,
            match_start: 0,
            match_end: 0,
            spans: Vec::new(),
            match_text: String::new(),
            occurrence: 0,
            base_location: None,
            image_ocr_location: None,
        };
        return Some(SearchFileGroup {
            path: candidate.path.clone(),
            title: candidate.title.clone(),
            rel_path,
            score,
            match_count: 0,
            title_matched: title_score > 0.0,
            mtime_ms,
            matches: vec![line],
        });
    }

    let content = std::fs::read_to_string(&candidate.path).ok()?;
    let document = ContentDocument::from_content(candidate, &content, workspace, ocr_snapshot)?;
    let context = EvalContext {
        file_name: &file_name,
        title: &candidate.title,
        rel_path: &rel_path,
        lines: &document.lines,
        paragraphs: &document.paragraphs,
        tasks: &document.tasks,
        note: &document.note,
        region: None,
        options,
    };
    let result = evaluate(&compiled.root, &context);
    if !result.matched {
        return None;
    }
    let (mut matches, match_count) = build_matches(
        &candidate.path,
        &file_name,
        &document,
        &result.highlight_terms,
        compiled,
        options.max_per_file.max(1),
    );
    let matches = if matches.is_empty() {
        let preferred = result
            .preferred_lines
            .iter()
            .filter_map(|line_no| document.lines.iter().find(|line| line.line == *line_no))
            .collect::<Vec<_>>();
        if preferred.is_empty() {
            vec![SearchResultLine {
                id: format!("{}:{}:0", candidate.path, document.navigation_line),
                path: candidate.path.clone(),
                line: document.navigation_line,
                content: document.navigation_text.clone(),
                score: 0.0,
                match_start: 0,
                match_end: 0,
                spans: Vec::new(),
                match_text: String::new(),
                occurrence: 0,
                base_location: document.navigation_base_location.clone(),
                image_ocr_location: None,
            }]
        } else {
            let mut rows = preferred
                .into_iter()
                .map(|line| SearchResultLine {
                    id: format!("{}:{}:0", candidate.path, line.line),
                    path: candidate.path.clone(),
                    line: line
                        .ocr_meta
                        .as_ref()
                        .map_or(line.line, |(img, _)| img.line),
                    content: line.text.clone(),
                    score: 0.0,
                    match_start: 0,
                    match_end: 0,
                    spans: Vec::new(),
                    match_text: String::new(),
                    occurrence: 0,
                    base_location: line.base_location.clone(),
                    image_ocr_location: line.ocr_meta.as_ref().map(|(img, ocr_ln)| {
                        crate::image_ocr::ImageOcrMatchLocation {
                            ordinal: img.ordinal,
                            note_line: img.line,
                            image_src: img.raw_src.clone(),
                            resolved_path: img.resolved_path.to_string_lossy().into_owned(),
                            is_pdf_page: false,
                            boxes: vec![ocr_ln.rect],
                        }
                    }),
                })
                .collect::<Vec<_>>();
            rows.sort_by_key(|line| line.line);
            rows.truncate(options.max_per_file.max(1));
            rows
        }
    } else {
        matches.truncate(options.max_per_file.max(1));
        matches
    };

    let mtime_ms = effective_mtime(candidate, &meta);
    let score = crate::search::normalize_rank(candidate.rank)
        + title_score
        + crate::search::score_path(&rel_path, &compiled.ranking_terms, options.case_sensitive)
        + (1.0 + match_count as f64).log2()
        + crate::search::score_recency(mtime_ms, now)
        + matches.first().map(|line| line.score * 0.4).unwrap_or(0.0);
    Some(SearchFileGroup {
        path: candidate.path.clone(),
        title: candidate.title.clone(),
        rel_path,
        score,
        match_count,
        title_matched: title_score > 0.0,
        mtime_ms,
        matches,
    })
}

pub(super) fn build_matches(
    path: &str,
    doc_label: &str,
    document: &ContentDocument,
    positive_terms: &HashMap<String, Option<HashSet<u32>>>,
    compiled: &CompiledQuery,
    max_per_file: usize,
) -> (Vec<SearchResultLine>, u32) {
    if positive_terms.is_empty() {
        return (Vec::new(), 0);
    }
    let patterns = positive_terms
        .iter()
        .filter(|(term, _)| {
            compiled
                .positive_text
                .iter()
                .any(|positive| positive == *term)
        })
        .filter_map(|(term, lines)| {
            compiled
                .root
                .find_text_matcher(term)
                .map(|matcher| (term.as_str(), lines.as_ref(), matcher))
        })
        .collect::<Vec<_>>();
    let mut scored = Vec::new();
    let mut total_matches = 0u32;
    let mut occurrences = HashMap::<String, u32>::new();
    for (index, line) in document.lines.iter().enumerate() {
        let mut spans = patterns
            .iter()
            .filter(|(_, allowed_lines, _)| {
                allowed_lines.is_none_or(|allowed| allowed.contains(&line.line))
            })
            .flat_map(|(_, _, matcher)| {
                crate::search::collect_line_spans(
                    &line.text,
                    matcher,
                    crate::search::MAX_SPANS_PER_LINE,
                )
            })
            .collect::<Vec<_>>();
        spans.sort_by_key(|span| (span.start, span.end));
        spans.dedup();
        spans = merge_spans(spans);
        if spans.is_empty() {
            continue;
        }
        total_matches = total_matches.saturating_add(spans.len() as u32);
        let match_text = utf16_slice(&line.text, &spans[0]);
        let mut this_occurrence = 0;
        for (span_index, span) in spans.iter().enumerate() {
            let key = utf16_slice(&line.text, span).to_lowercase();
            let occurrence = occurrences.entry(key).or_insert(0);
            if span_index == 0 {
                this_occurrence = *occurrence;
            }
            *occurrence += 1;
        }
        let (raw_preview, raw_preview_spans) = crate::search::build_preview(&line.text, &spans);
        let (effective_line, content, preview_spans, image_ocr_location) =
            if let Some((img_ref, ocr_line)) = &line.ocr_meta {
                let boxes = crate::image_ocr::compute_match_boxes(ocr_line, &spans);
                let is_pdf = img_ref.raw_src.is_empty();
                let (fmt_content, fmt_spans) = crate::image_ocr::format_ocr_hit_preview(
                    doc_label,
                    img_ref.ordinal,
                    is_pdf,
                    &raw_preview,
                    &raw_preview_spans,
                );
                (
                    img_ref.line,
                    fmt_content,
                    fmt_spans,
                    Some(crate::image_ocr::ImageOcrMatchLocation {
                        ordinal: img_ref.ordinal,
                        note_line: img_ref.line,
                        image_src: img_ref.raw_src.clone(),
                        resolved_path: img_ref.resolved_path.to_string_lossy().into_owned(),
                        is_pdf_page: is_pdf,
                        boxes,
                    }),
                )
            } else {
                (line.line, raw_preview, raw_preview_spans, None)
            };
        let first = preview_spans
            .first()
            .copied()
            .unwrap_or(SearchMatchSpan { start: 0, end: 0 });
        scored.push(SearchResultLine {
            id: format!("{path}:{}:{}", line.line, spans[0].start),
            path: path.to_owned(),
            line: effective_line,
            content,
            score: crate::search::score_line(&line.text, &spans, index),
            match_start: first.start,
            match_end: first.end,
            spans: preview_spans,
            match_text,
            occurrence: this_occurrence,
            base_location: line.base_location.clone(),
            image_ocr_location,
        });
    }
    scored.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.line.cmp(&right.line))
    });
    scored.truncate(max_per_file);
    (scored, total_matches)
}

pub(super) fn scan_ocr_pdf_groups_expression(
    workspace: &Path,
    snap: &crate::image_ocr::OcrWorkspaceSnapshot,
    compiled: &CompiledQuery,
    options: &SearchOptions,
    now: i64,
) -> Vec<SearchFileGroup> {
    if !options.extensions.is_empty()
        && !options
            .extensions
            .iter()
            .any(|e| e.eq_ignore_ascii_case(".pdf"))
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    for pages in snap.pdf_documents().values() {
        let Some((_, first_entry)) = pages.first() else {
            continue;
        };
        let Some((pdf_rel, _)) = first_entry.rel_key.rsplit_once("#page=") else {
            continue;
        };
        let full_path = workspace.join(pdf_rel);
        let Some((_, mtime_ms)) = crate::image_ocr::file_size_and_mtime_ms(&full_path) else {
            continue;
        };
        let file_name = full_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| pdf_rel.to_owned());
        let title = full_path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| file_name.clone());
        let path_str = full_path.to_string_lossy().into_owned();
        if prefilter(
            &compiled.root,
            &file_name,
            &title,
            pdf_rel,
            options.case_sensitive,
        ) == Tri::No
        {
            continue;
        }
        let mut lines = Vec::new();
        let mut paragraphs = Vec::new();
        for (page_no, entry) in pages {
            let mut para_indices = Vec::new();
            let mut para_texts = Vec::new();
            let page_ref = crate::image_ocr::NoteImageRef {
                ordinal: *page_no,
                line: *page_no,
                alt: String::new(),
                raw_src: String::new(),
                resolved_path: full_path.clone(),
                rel_key: entry.rel_key.clone(),
            };
            for (ocr_idx, ocr_line) in entry.payload.lines.iter().enumerate() {
                if ocr_line.text.trim().is_empty() {
                    continue;
                }
                para_indices.push(lines.len());
                para_texts.push(ocr_line.text.clone());
                lines.push(LineRecord {
                    text: ocr_line.text.clone(),
                    line: page_no.saturating_mul(2048).saturating_add(ocr_idx as u32),
                    base_location: None,
                    ocr_meta: Some((page_ref.clone(), ocr_line.clone())),
                });
            }
            if !para_indices.is_empty() {
                paragraphs.push(ParagraphRecord {
                    lines: para_indices,
                    text: para_texts.join("\n"),
                });
            }
        }
        if lines.is_empty() {
            continue;
        }
        let dummy_note = note_parser::ParsedNote::default();
        let doc = ContentDocument {
            lines,
            paragraphs,
            tasks: Vec::new(),
            note: dummy_note,
            navigation_line: 1,
            navigation_text: title.clone(),
            navigation_base_location: None,
        };
        let context = EvalContext {
            file_name: &file_name,
            title: &title,
            rel_path: pdf_rel,
            lines: &doc.lines,
            paragraphs: &doc.paragraphs,
            tasks: &doc.tasks,
            note: &doc.note,
            region: None,
            options,
        };
        let eval = evaluate(&compiled.root, &context);
        if !eval.matched {
            continue;
        }
        let (mut matches, match_count) = build_matches(
            &path_str,
            &file_name,
            &doc,
            &eval.highlight_terms,
            compiled,
            options.max_per_file.max(1),
        );
        if matches.is_empty() {
            continue;
        }
        matches.truncate(options.max_per_file.max(1));
        let title_score =
            crate::search::score_title(&title, &compiled.ranking_terms, options.case_sensitive);
        let score = title_score
            + crate::search::score_path(pdf_rel, &compiled.ranking_terms, options.case_sensitive)
            + (1.0 + match_count as f64).log2()
            + crate::search::score_recency(mtime_ms, now)
            + matches[0].score * 0.4;
        out.push(SearchFileGroup {
            path: path_str,
            title,
            rel_path: pdf_rel.to_owned(),
            score,
            match_count,
            title_matched: title_score > 0.0,
            mtime_ms,
            matches,
        });
    }
    out
}

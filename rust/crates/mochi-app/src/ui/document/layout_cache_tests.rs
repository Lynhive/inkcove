use super::*;

#[test]
fn cached_editor_layout_reuses_unchanged_blocks_after_an_edit() {
    let source = (0..320)
        .map(|i| format!("稳定段落 {i} 中文 words **重点** tail"))
        .collect::<Vec<_>>()
        .join("\n\n");
    let parsed = parse_ranged(&source);
    let mut cache = LayoutCache::default();
    let first = layout_editor_cached(&parsed.blocks, &source, None, 420.0, &|_| None, &mut cache);
    let (_, first_hits, first_misses) = cache.stats();
    assert_eq!(first_hits, 0);
    assert!(first_misses >= 300, "每个新段落都应先建立局部缓存");

    let edited = source.replacen("稳定段落 0", "稳定段落 0 修改", 1);
    let next = parse_ranged(&edited);
    let second = layout_editor_cached(&next.blocks, &edited, None, 420.0, &|_| None, &mut cache);
    let (_, second_hits, second_misses) = cache.stats();
    assert!(
        second_hits >= 300,
        "编辑一个块后应命中其余段落缓存: {second_hits}"
    );
    assert!(
        second_misses <= first_misses + 1,
        "只有被编辑的段落需要重新断行"
    );

    // 缓存保存的是局部行；重组时仍会重新生成当前的
    // 块索引和 y 坐标，因此源码偏移改变后，未变的块
    // 看起来仍与之前完全一致。
    let first_stable = first
        .lines
        .iter()
        .filter(|line| line.block == 2)
        .map(|line| (line.runs.clone(), line.visible_start, line.height))
        .collect::<Vec<_>>();
    let second_stable = second
        .lines
        .iter()
        .filter(|line| line.block == 2)
        .map(|line| (line.runs.clone(), line.visible_start, line.height))
        .collect::<Vec<_>>();
    assert_eq!(first_stable, second_stable);
}

#[test]
fn cached_editor_layout_keeps_an_active_snapshot_beyond_fifo_limit() {
    let count = MAX_WRAPPED_ENTRIES + 64;
    let source = (0..count)
        .map(|i| format!("# 唯一标题 {i}\n稳定段落 {i} words **重点** tail"))
        .collect::<Vec<_>>()
        .join("\n\n");
    let parsed = parse_ranged(&source);
    let mut cache = LayoutCache::default();
    layout_editor_cached(&parsed.blocks, &source, None, 420.0, &|_| None, &mut cache);
    let (first_entries, first_hits, first_misses) = cache.stats();
    assert_eq!(first_hits, 0);
    assert!(
        first_entries > MAX_WRAPPED_ENTRIES,
        "an active document should not be truncated at the legacy FIFO limit"
    );
    assert!(first_misses > MAX_WRAPPED_ENTRIES);

    let edited = source.replacen("唯一标题 0", "唯一标题 0 修改", 1);
    let next = parse_ranged(&edited);
    layout_editor_cached(&next.blocks, &edited, None, 420.0, &|_| None, &mut cache);
    let (second_entries, second_hits, second_misses) = cache.stats();
    assert_eq!(second_entries, first_entries);
    assert_eq!(second_misses - first_misses, 1);
    assert_eq!(second_hits - first_hits, first_misses - 1);
    assert!(cache.active_generation.is_none());
}

#[test]
fn layout_cache_closes_cancelled_generations_before_the_next_pass() {
    let mut cache = LayoutCache::default();
    cache.prepare();
    for i in 0..32 {
        let text = format!("取消前的缓存 {i}");
        cache.wrapped(&text, TextStyle::Document, 420.0);
    }
    assert_eq!(cache.entries, 32);

    // 模拟渐进加载过程在调用
    // finish_generation 之前被取消。下一轮会先结束旧过程，再开始新的
    // 活动快照。
    cache.prepare();
    for i in 0..3 {
        let text = format!("新的缓存 {i}");
        cache.wrapped(&text, TextStyle::Document, 420.0);
    }
    assert_eq!(cache.entries, 35);

    // 再次重启时，应丢弃第一次被放弃的快照，
    // 不要一直保留已经取消的编辑内容。
    cache.prepare();
    assert_eq!(cache.entries, 3);
    assert!(cache.active_generation.is_some());
}

#[test]
fn editor_chunks_match_full_layout_for_mixed_markdown() {
    let source = concat!(
        "前文🙂\r\n\r\n",
        "# 标题\r\n\r\n",
        "- 列表一\r\n- 列表二\r\n\r\n",
        "| A | B |\r\n| --- | --- |\r\n| 中文 | 2 |\r\n\r\n",
        "```rust\r\nlet value = 1;\r\n```\r\n\r\n",
        ":::mochi-highlight title=\"容器\"\r\n容器内文\r\n:::\r\n\r\n",
        "尾部空白\r\n",
    );
    let parsed = parse_ranged(source);
    let mut full_cache = LayoutCache::default();
    let full = layout_editor_cached(
        &parsed.blocks,
        source,
        None,
        420.0,
        &|_| None,
        &mut full_cache,
    );

    let mut chunk_cache = LayoutCache::default();
    let mut progress = LayoutProgress::default();
    let mut lines = Vec::new();
    let mut headings = Vec::new();
    while !progress.is_complete(parsed.blocks.len()) {
        let before = progress.next_block;
        let chunk = layout_editor_chunk(
            &parsed.blocks,
            source,
            420.0,
            &|_| None,
            &mut chunk_cache,
            &mut progress,
            Duration::from_micros(50),
        );
        lines.extend(chunk.lines);
        headings.extend(chunk.headings);
        if progress.next_block == before {
            let chunk = layout_editor_chunk(
                &parsed.blocks,
                source,
                420.0,
                &|_| None,
                &mut chunk_cache,
                &mut progress,
                Duration::from_millis(1),
            );
            lines.extend(chunk.lines);
            headings.extend(chunk.headings);
            assert!(progress.next_block > before || progress.is_complete(parsed.blocks.len()));
        }
    }
    assert_eq!(lines, full.lines);
    assert_eq!(headings, full.headings);
    assert_eq!(progress.y + padding_bottom(), full.height);
    assert_eq!(chunk_cache.active_generation, None);
}

#[test]
fn editor_heading_separator_chunks_match_cached_and_uncached_layouts() {
    let source =
        "前文\r\n\r\n\r\n## 运行态\r\n\r\n进程正在占用 CPU\r\n\r\n## 就绪态\r\n\r\n\r\n正文\r\n";
    let parsed = parse_ranged(source);
    let uncached = layout_editor(&parsed.blocks, source, None, 420.0, &|_| None);
    let mut cache = LayoutCache::default();
    let cached = layout_editor_cached(&parsed.blocks, source, None, 420.0, &|_| None, &mut cache);
    assert_eq!(cached.lines, uncached.lines);
    assert_eq!(cached.height, uncached.height);

    let mut cache = LayoutCache::default();
    let mut progress = LayoutProgress::default();
    let mut lines = Vec::new();
    let mut headings = Vec::new();
    while !progress.is_complete(parsed.blocks.len()) {
        let before = progress.next_block;
        let chunk = layout_editor_chunk(
            &parsed.blocks,
            source,
            420.0,
            &|_| None,
            &mut cache,
            &mut progress,
            Duration::ZERO,
        );
        assert_eq!(progress.next_block, before + 1);
        lines.extend(chunk.lines);
        headings.extend(chunk.headings);
    }
    assert_eq!(lines, cached.lines);
    assert_eq!(headings, cached.headings);
    assert_eq!(progress.y + padding_bottom(), cached.height);
}

#[test]
fn chunk_panel_events_match_linear_lookup_for_nested_adjacent_and_empty_containers() {
    let source = concat!(
        "<details>\n",
        "<summary>关闭外层</summary>\n",
        "隐藏外层\n",
        "<details open>\n",
        "<summary>打开内层</summary>\n",
        "隐藏内层\n",
        "</details>\n",
        "</details>\n",
        "<details open>\n",
        "<summary>相邻 A</summary>\n",
        "A\n",
        "</details>\n",
        "<details open>\n",
        "<summary>相邻 B</summary>\n",
        "</details>\n",
        ":::mochi-highlight title=\"外层\"\n",
        "外层\n",
        "<details open>\n",
        "<summary>内层</summary>\n",
        "内层\n",
        "</details>\n",
        ":::\n",
        "尾部\n",
    );
    let parsed = parse_ranged(source);
    let reference_state = |bi: usize| {
        let offset = parsed.blocks[bi].start;
        parsed
            .blocks
            .iter()
            .filter_map(|block| match &block.block {
                Block::Container(panel) if panel.body.contains(&offset) => {
                    Some((!panel.open) as usize)
                }
                _ => None,
            })
            .fold((0usize, 0usize), |(depth, closed), is_closed| {
                (depth + 1, closed + is_closed)
            })
    };

    let mut cache = LayoutCache::default();
    let mut progress = LayoutProgress::default();
    let mut lines = Vec::new();
    let mut headings = Vec::new();
    while !progress.is_complete(parsed.blocks.len()) {
        let before = progress.next_block;
        let chunk = layout_editor_chunk(
            &parsed.blocks,
            source,
            420.0,
            &|_| None,
            &mut cache,
            &mut progress,
            Duration::ZERO,
        );
        assert_eq!(progress.next_block, before + 1);
        let (depth, closed) = reference_state(before);
        assert_eq!(progress.panel_depth, depth, "panel depth at block {before}");
        assert_eq!(
            progress.closed_panels, closed,
            "closed panels at block {before}"
        );
        lines.extend(chunk.lines);
        headings.extend(chunk.headings);
    }

    let mut full_cache = LayoutCache::default();
    let full = layout_editor_cached(
        &parsed.blocks,
        source,
        None,
        420.0,
        &|_| None,
        &mut full_cache,
    );
    assert_eq!(lines, full.lines);
    assert_eq!(headings, full.headings);
    assert_eq!(progress.y + padding_bottom(), full.height);
}

#[test]
fn layout_cache_has_hard_entry_and_memory_limits() {
    let mut cache = LayoutCache::default();
    for i in 0..(MAX_WRAPPED_ENTRIES + 512) {
        cache.wrapped(&format!("cache entry {i}"), TextStyle::Document, 400.0);
    }
    assert!(cache.entries <= MAX_WRAPPED_ENTRIES);
    assert!(cache.bytes <= MAX_WRAPPED_BYTES);
    assert_eq!(cache.order.len(), cache.entries);
}

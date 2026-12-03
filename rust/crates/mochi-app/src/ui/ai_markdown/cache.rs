//! 缓存 AI Markdown 的解析和排版结果，并为流式输出提供 Frozen Prefix + Mutable Tail 增量排版。
use super::*;
use std::hash::{Hash, Hasher};

fn fnv1a_hash(
    source: &str,
    locale: &str,
    width: u32,
    standalone: bool,
    prefs: mochi_core::ai::rich_response::RenderPrefs,
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    width.hash(&mut hasher);
    standalone.hash(&mut hasher);
    prefs.images.hash(&mut hasher);
    prefs.html.hash(&mut hasher);
    locale.hash(&mut hasher);
    source.len().hash(&mut hasher);
    source.hash(&mut hasher);
    hasher.finish()
}

fn shift_anchors(node: &mut Node, offset: usize) {
    if offset == 0 {
        return;
    }
    node.anchor = node.anchor.saturating_add(offset);
    for child in &mut node.children {
        shift_anchors(child, offset);
    }
}

fn build(
    source: &str,
    width: f32,
    standalone: bool,
    prefs: mochi_core::ai::rich_response::RenderPrefs,
) -> Layout {
    let mut builder = Builder {
        layout: Layout::default(),
        standalone,
        base: TextStyle::Ai {
            kind: 0,
            standalone,
        }
        .font_size(),
        prefs,
        pending_break: BreakBefore::None,
    };
    if source.is_empty() {
        return builder.layout;
    }
    let root = if source.len() > 4 * 1024 * 1024 {
        None
    } else {
        parse(&normalize_math_delimiters(source.trim_end()), prefs.images).ok()
    };
    // 图片的去向和尺寸取决于工作区与已下载的网络图片。
    builder.layout.uses_context = source.contains("![");
    builder.layout.height = if let Some(root) = root {
        builder.node(&root, 0.0, 0.0, width.max(1.0), Tone::Normal)
    } else {
        builder.inline(
            &[Run::plain(mochi_i18n::text(
                "surfaces.markdown.content_limit",
            ))],
            0.0,
            0.0,
            width,
            builder.style(0),
            Tone::Muted,
        )
    };
    builder.layout
}

/// 扫描 Markdown 源码，找到一个可以安全冻结的前缀字节边界。
///
/// 边界严格落在顶层块之间的空行之后，且后续行已开启新的顶层块，保证前缀的
/// 解析与排版不会再因后续追加的 token（如 Setext 下划线、列表续行、引用续行、
/// 未闭合围栏代码块、数学定界符或引用链接定义）而改变。
struct FreezeBoundary {
    offset: usize,
    normalized_chunk: Option<String>,
}

#[cfg(test)]
fn find_safe_freeze_boundary(source: &str) -> usize {
    find_safe_freeze_boundary_from(source, 0).offset
}

fn find_safe_freeze_boundary_from(source: &str, frozen_len: usize) -> FreezeBoundary {
    if source.len() > 4 * 1024 * 1024 {
        return FreezeBoundary {
            offset: 0,
            normalized_chunk: None,
        };
    }
    // 含引用链接/脚注定义时保守回退，避免后文定义改变前文链接解析。
    if contains_reference_definition(source) {
        return FreezeBoundary {
            offset: 0,
            normalized_chunk: None,
        };
    }

    let mut fence: Option<(u8, usize)> = None;
    let mut in_dollar_math = false;
    let mut in_bracket_math = false;
    let mut offset = 0usize;
    let mut prev_blank = false;
    let mut prev_blank_end = 0usize;
    let mut prev_was_list = false;
    let mut prev_was_quote = false;
    let mut safe_boundary = 0usize;

    for raw_line in source.split_inclusive('\n') {
        let line_start = offset;
        offset += raw_line.len();
        let line = raw_line.trim_end_matches(['\r', '\n']);
        let trimmed_start = line.trim_start_matches([' ', '\t']);
        let indent = line.len() - trimmed_start.len();
        let trimmed = trimmed_start.trim_end();

        if let Some((fence_ch, fence_len)) = fence {
            if indent <= 3 {
                let count = trimmed.bytes().take_while(|&b| b == fence_ch).count();
                if count >= fence_len && trimmed[count..].trim().is_empty() {
                    fence = None;
                }
            }
            prev_blank = false;
            continue;
        }

        if in_dollar_math {
            if trimmed == "$$" || (trimmed.ends_with("$$") && trimmed.len() >= 2) {
                in_dollar_math = false;
            }
            prev_blank = false;
            continue;
        }

        if in_bracket_math {
            if trimmed.contains("\\]") {
                in_bracket_math = false;
            }
            prev_blank = false;
            continue;
        }

        if trimmed.is_empty() {
            prev_blank = true;
            prev_blank_end = offset;
            continue;
        }

        let is_list_line = is_list_marker(trimmed_start);
        let is_quote_line = trimmed_start.starts_with('>');
        let is_indented_continuation = indent >= 2;
        let is_setext = is_setext_underline(trimmed);

        if prev_blank
            && prev_blank_end > 0
            && !is_indented_continuation
            && !is_setext
            && !(prev_was_list && is_list_line)
            && !(prev_was_quote && is_quote_line)
        {
            safe_boundary = line_start;
        }

        prev_blank = false;
        if let Some((ch, len)) = opening_fence(trimmed, indent) {
            fence = Some((ch, len));
            prev_was_list = false;
            prev_was_quote = false;
            continue;
        }
        if trimmed == "$$" || (trimmed.starts_with("$$") && !trimmed[2..].contains("$$")) {
            in_dollar_math = true;
            prev_was_list = false;
            prev_was_quote = false;
            continue;
        }
        if trimmed.contains("\\[") && !trimmed.contains("\\]") {
            in_bracket_math = true;
            prev_was_list = false;
            prev_was_quote = false;
            continue;
        }
        prev_was_list = is_list_line || (prev_was_list && is_indented_continuation);
        prev_was_quote = is_quote_line;
    }

    if safe_boundary > frozen_len {
        let candidate = &source[frozen_len..safe_boundary];
        if candidate.contains("\\(") || candidate.contains("\\[") {
            // Reuse the normalizer's code-span protection. An escaped unmatched
            // opener means its closer may still arrive in a later chunk.
            let normalized = normalize_math_delimiters(candidate);
            if (candidate.contains("\\(") && normalized.contains("\\\\("))
                || (candidate.contains("\\[") && normalized.contains("\\\\["))
            {
                return FreezeBoundary {
                    offset: frozen_len,
                    normalized_chunk: None,
                };
            }
            return FreezeBoundary {
                offset: safe_boundary,
                normalized_chunk: Some(normalized),
            };
        }
    }
    FreezeBoundary {
        offset: safe_boundary,
        normalized_chunk: None,
    }
}

fn opening_fence(trimmed: &str, indent: usize) -> Option<(u8, usize)> {
    if indent > 3 {
        return None;
    }
    let first = *trimmed.as_bytes().first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let count = trimmed.bytes().take_while(|&b| b == first).count();
    if count < 3 {
        return None;
    }
    if first == b'`' && trimmed[count..].contains('`') {
        return None;
    }
    Some((first, count))
}

fn is_list_marker(trimmed_start: &str) -> bool {
    let bytes = trimmed_start.as_bytes();
    if bytes.len() >= 2
        && matches!(bytes[0], b'-' | b'*' | b'+')
        && matches!(bytes[1], b' ' | b'\t')
    {
        return true;
    }
    let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    digits > 0
        && digits <= 9
        && bytes.get(digits).is_some_and(|b| matches!(b, b'.' | b')'))
        && bytes
            .get(digits + 1)
            .is_some_and(|b| matches!(b, b' ' | b'\t'))
}

fn is_setext_underline(trimmed: &str) -> bool {
    let bytes = trimmed.as_bytes();
    !bytes.is_empty() && matches!(bytes[0], b'=' | b'-') && bytes.iter().all(|&b| b == bytes[0])
}

fn contains_reference_definition(source: &str) -> bool {
    source.lines().any(|line| {
        let trimmed = line.trim_start_matches(' ');
        if !trimmed.starts_with('[') {
            return false;
        }
        trimmed
            .find("]:")
            .is_some_and(|close| close > 1 && !trimmed[1..close].contains('['))
    })
}

#[derive(Default)]
pub(super) struct StreamingCache {
    epoch: u64,
    locale: &'static str,
    width: u32,
    standalone: bool,
    prefs: mochi_core::ai::rich_response::RenderPrefs,
    generation: u64,
    /// 已冻结的前缀源码（始终严格等于当前流式文本的前缀）。
    frozen_source: String,
    /// 已冻结前缀经过数学定界符规范化后的字节长度，用于对齐解析器 anchor。
    frozen_normalized_len: usize,
    /// 已 seal() 的前缀排版结果，克隆为 O(1) Rc 复制。
    frozen_layout: Layout,
    frozen_cy: f32,
    frozen_bottom_margin: f32,
    frozen_has_block: bool,
    /// 最近一次完整渲染快照（光标闪烁、滚动、悬浮时 O(1) 命中）。
    last_source: String,
    last_result: Option<Rc<Layout>>,
}

impl StreamingCache {
    fn matches_env(
        &self,
        epoch: u64,
        locale: &'static str,
        width: u32,
        standalone: bool,
        prefs: mochi_core::ai::rich_response::RenderPrefs,
        generation: u64,
    ) -> bool {
        self.epoch == epoch
            && self.locale == locale
            && self.width == width
            && self.standalone == standalone
            && self.prefs == prefs
            && (self.generation == generation || !self.frozen_layout.uses_context)
    }

    fn reset(
        &mut self,
        epoch: u64,
        locale: &'static str,
        width: u32,
        standalone: bool,
        prefs: mochi_core::ai::rich_response::RenderPrefs,
        generation: u64,
    ) {
        self.epoch = epoch;
        self.locale = locale;
        self.width = width;
        self.standalone = standalone;
        self.prefs = prefs;
        self.generation = generation;
        self.frozen_source.clear();
        self.frozen_normalized_len = 0;
        self.frozen_layout = Layout::default();
        self.frozen_cy = 0.0;
        self.frozen_bottom_margin = 0.0;
        self.frozen_has_block = false;
        self.last_source.clear();
        self.last_result = None;
    }

    fn append_chunk(
        &mut self,
        normalized_chunk: &str,
        normalized_anchor_offset: usize,
        width: f32,
        standalone: bool,
        prefs: mochi_core::ai::rich_response::RenderPrefs,
    ) -> usize {
        let normalized_len = normalized_chunk.len();
        let trimmed = normalized_chunk.trim_end();
        if trimmed.is_empty() {
            return normalized_len;
        }
        let Ok(mut root) = parse(trimmed, prefs.images) else {
            return normalized_len;
        };
        shift_anchors(&mut root, normalized_anchor_offset);
        let mut builder = Builder {
            layout: std::mem::take(&mut self.frozen_layout),
            standalone,
            base: TextStyle::Ai {
                kind: 0,
                standalone,
            }
            .font_size(),
            prefs,
            pending_break: BreakBefore::None,
        };
        builder.layout.uses_context |= normalized_chunk.contains("![");
        builder.append_top_level(
            &root.children,
            width.max(1.0),
            &mut self.frozen_cy,
            &mut self.frozen_bottom_margin,
            &mut self.frozen_has_block,
        );
        builder.layout.height = self.frozen_cy;
        builder.layout.seal();
        self.frozen_layout = builder.layout;
        normalized_len
    }
}

/// 流式 AI 回复专用增量排版：
/// - 已闭合的前缀块冻结在 `SharedVec`（AVL 持久树），每帧克隆为 O(1)；
/// - 仅重新解析和排版末尾活跃块，复杂度从 O(L²) 降至 O(tail)；
/// - 流式消息的中间前缀只用于当前布局，不写入历史消息的共享 LRU 缓存。
pub fn layout_streaming(source: &str, width: f32, standalone: bool) -> Rc<Layout> {
    let width = if width.is_finite() {
        width.max(1.0)
    } else {
        1.0
    };
    let width_bits = width.to_bits();
    let epoch = crate::ui::measurement::epoch();
    let locale = mochi_i18n::locale();
    let prefs = rich::prefs();
    let generation = rich::generation();

    if source.is_empty() || source.len() > 4 * 1024 * 1024 {
        return Rc::new(build(source, width, standalone, prefs));
    }

    STREAMING_CACHE.with(|cell| {
        let mut state = cell.borrow_mut();
        if !state.matches_env(epoch, locale, width_bits, standalone, prefs, generation) {
            state.reset(epoch, locale, width_bits, standalone, prefs, generation);
        }

        if state.last_source == source {
            if let Some(hit) = &state.last_result {
                if state.generation == generation || !hit.uses_context {
                    return Rc::clone(hit);
                }
            }
        }

        if !source.starts_with(&state.frozen_source) {
            state.reset(epoch, locale, width_bits, standalone, prefs, generation);
        }

        let mut freeze = find_safe_freeze_boundary_from(source, state.frozen_source.len());
        // A newly arrived reference definition can make an earlier shortcut
        // reference link resolvable. If the safe boundary moved behind an
        // already frozen prefix, discard that prefix before laying out again.
        if freeze.offset < state.frozen_source.len() {
            state.reset(epoch, locale, width_bits, standalone, prefs, generation);
            freeze = find_safe_freeze_boundary_from(source, 0);
        }
        if freeze.offset > state.frozen_source.len() {
            let old_len = state.frozen_source.len();
            let newly_frozen = &source[old_len..freeze.offset];
            let normalized_chunk = freeze.normalized_chunk.as_deref().unwrap_or(newly_frozen);
            let anchor_offset = state.frozen_normalized_len;
            let normalized_len =
                state.append_chunk(normalized_chunk, anchor_offset, width, standalone, prefs);
            state.frozen_normalized_len += normalized_len;
            state.frozen_source.push_str(newly_frozen);
        }

        let frozen_len = state.frozen_source.len();
        let tail = &source[frozen_len..];
        let result = if frozen_len == 0 {
            Rc::new(build(source, width, standalone, prefs))
        } else if tail.trim_end().is_empty() {
            Rc::new(state.frozen_layout.clone())
        } else {
            let mut builder = Builder {
                layout: state.frozen_layout.clone(),
                standalone,
                base: TextStyle::Ai {
                    kind: 0,
                    standalone,
                }
                .font_size(),
                prefs,
                pending_break: BreakBefore::None,
            };
            let mut cy = state.frozen_cy;
            let mut prev_bottom = state.frozen_bottom_margin;
            let mut has_block = state.frozen_has_block;
            builder.layout.uses_context |= tail.contains("![");
            if let Ok(mut root) = parse(&normalize_math_delimiters(tail.trim_end()), prefs.images) {
                shift_anchors(&mut root, state.frozen_normalized_len);
                builder.append_top_level(
                    &root.children,
                    width,
                    &mut cy,
                    &mut prev_bottom,
                    &mut has_block,
                );
            }
            builder.layout.height = cy;
            Rc::new(builder.layout)
        };

        state.generation = generation;
        state.last_source.clear();
        state.last_source.push_str(source);
        state.last_result = Some(Rc::clone(&result));
        result
    })
}

pub(super) const CACHE_ENTRIES: usize = 64;

pub(super) const CACHE_BYTES: usize = 4 * 1024 * 1024;

pub(super) struct Cached {
    pub(super) hash: u64,
    pub(super) source: String,
    pub(super) locale: &'static str,
    pub(super) width: u32,
    pub(super) standalone: bool,
    pub(super) prefs: mochi_core::ai::rich_response::RenderPrefs,
    /// 构建时的上下文代数；只对用到上下文的排版有意义。
    pub(super) generation: u64,
    pub(super) value: Rc<Layout>,
    pub(super) bytes: usize,
}

#[derive(Default)]
pub(super) struct Cache {
    pub(super) epoch: u64,
    pub(super) entries: VecDeque<Cached>,
    pub(super) bytes: usize,
}

pub fn layout(source: &str, width: f32, standalone: bool) -> Rc<Layout> {
    let width = if width.is_finite() {
        width.max(1.0)
    } else {
        1.0
    };
    let width_bits = width.to_bits();
    let epoch = crate::ui::measurement::epoch();
    let locale = mochi_i18n::locale();
    let prefs = rich::prefs();
    let generation = rich::generation();
    let hash = fnv1a_hash(source, locale, width_bits, standalone, prefs);
    if let Some(hit) = CACHE.with(|cache| {
        let mut c = cache.borrow_mut();
        if c.epoch != epoch {
            *c = Cache {
                epoch,
                ..Default::default()
            };
        }
        let index = c.entries.iter().position(|e| {
            e.hash == hash
                && e.width == width_bits
                && e.locale == locale
                && e.standalone == standalone
                && e.prefs == prefs
                && (e.generation == generation || !e.value.uses_context)
                && e.source == source
        })?;
        let hit = c.entries.remove(index).unwrap();
        let value = hit.value.clone();
        c.entries.push_back(hit);
        Some(value)
    }) {
        return hit;
    }
    let value = Rc::new(build(source, width, standalone, prefs));
    // 统计的是保留下来的分配载荷，不是进程 RSS，也不算外部持有的 Rc。
    let payload = value
        .items
        .iter()
        .map(|i| match i {
            Item::Text { run, .. } => run.text.capacity(),
            Item::CodeHeader { language, .. } => language.capacity(),
            Item::Math { tex, .. } => tex.capacity(),
            Item::ObjectCard { label, detail, .. } => label.capacity() + detail.capacity(),
            Item::Picture { src, alt, .. } => src.capacity() + alt.capacity(),
            _ => 0,
        })
        .sum::<usize>();
    let actions = value.actions.capacity() * std::mem::size_of::<CopyTarget>()
        + value
            .actions
            .iter()
            .map(|a| {
                a.payload.text.capacity() + a.payload.html.as_ref().map_or(0, |h| h.capacity())
            })
            .sum::<usize>();
    let links = value.links.capacity() * std::mem::size_of::<LinkTarget>()
        + value
            .links
            .iter()
            .map(|link| link.target.capacity())
            .sum::<usize>();
    let bytes = source.len()
        + value.items.capacity() * std::mem::size_of::<Item>()
        + payload
        + actions
        + links
        + value.scroll_regions.capacity() * std::mem::size_of::<ScrollRegion>()
        + value
            .embeds
            .iter()
            .map(|e| e.source.len() + e.title.capacity())
            .sum::<usize>();
    if bytes <= CACHE_BYTES {
        CACHE.with(|cache| {
            let mut c = cache.borrow_mut();
            while c.entries.len() >= CACHE_ENTRIES || c.bytes + bytes > CACHE_BYTES {
                let old = c.entries.pop_front().unwrap();
                c.bytes -= old.bytes;
            }
            c.bytes += bytes;
            c.entries.push_back(Cached {
                hash,
                source: source.into(),
                locale,
                width: width_bits,
                standalone,
                prefs,
                generation,
                value: value.clone(),
                bytes,
            });
        });
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ResetSettings;

    impl Drop for ResetSettings {
        fn drop(&mut self) {
            crate::ui::settings_values::reset();
        }
    }

    #[test]
    fn math_measurement_uses_the_active_ai_body_font() {
        for standalone in [false, true] {
            let style = TextStyle::Ai {
                kind: 0,
                standalone,
            };
            let result = build("$$x$$", 280.0, standalone, Default::default());
            let size = result.items.iter().find_map(|item| match item {
                Item::Math { size, .. } => Some(*size),
                _ => None,
            });
            assert_eq!(size, Some(style.font_size() * 1.08));
        }
    }

    #[test]
    fn changing_ai_font_setting_invalidates_cached_markdown_geometry() {
        use mochi_core::app_settings::{AppSettings, SettingValue};

        let fixture = crate::test_support::SettingsFixture::new();
        let settings = AppSettings::new(fixture.service());
        let font = mochi_core::app_settings::descriptor("assistant.messageFontSize")
            .expect("assistant message font descriptor");
        settings.write(font, &SettingValue::Number(14.0));
        crate::ui::settings_values::load(&settings);
        let _reset = ResetSettings;
        let first = layout("$$x$$", 280.0, false);
        let first_size = first.items.iter().find_map(|item| match item {
            Item::Math { size, .. } => Some(*size),
            _ => None,
        });
        let epoch = crate::ui::measurement::epoch();

        settings.write(font, &SettingValue::Number(18.0));
        crate::ui::settings_values::load(&settings);
        assert_ne!(crate::ui::measurement::epoch(), epoch);
        let second = layout("$$x$$", 280.0, false);
        let second_size = second.items.iter().find_map(|item| match item {
            Item::Math { size, .. } => Some(*size),
            _ => None,
        });

        assert!(!Rc::ptr_eq(&first, &second));
        assert!(first_size.unwrap() < second_size.unwrap());
        assert_eq!(second_size, Some(18.0 * 1.08));
    }

    #[test]
    fn streaming_layout_matches_full_layout_and_does_not_pollute_history_cache() {
        let historical = "Historical message that must stay cached.";
        let cached_before = layout(historical, 420.0, false);

        let full = concat!(
            "# Architecture Overview\n\n",
            "First paragraph with **bold** and `inline code`.\n\n",
            "```rust\nfn fast(x: usize) -> usize {\n    x * 2\n}\n```\n\n",
            "$$\nE = mc^2\n$$\n\n",
            "- item one\n- item two\n\n",
            "> quoted block\n\n",
            "| Col A | Col B |\n| --- | --- |\n| 1 | 2 |\n\n",
            "Final summary paragraph."
        );

        let mut acc = String::new();
        let mut last = Rc::new(Layout::default());
        for chunk in full.as_bytes().chunks(13) {
            acc.push_str(std::str::from_utf8(chunk).expect("ascii test input"));
            last = layout_streaming(&acc, 420.0, false);
        }

        let one_shot = build(full, 420.0, false, rich::prefs());
        assert!((last.height - one_shot.height).abs() < 0.01);
        assert_eq!(last.items.len(), one_shot.items.len());
        assert_eq!(last.actions.len(), one_shot.actions.len());
        assert_eq!(last.links.len(), one_shot.links.len());

        // Historical message must still be a direct Rc cache hit (not evicted by streaming).
        let cached_after = layout(historical, 420.0, false);
        assert!(Rc::ptr_eq(&cached_before, &cached_after));
    }

    #[test]
    fn freeze_boundary_never_splits_open_fence_or_math() {
        let open_fence = "Intro\n\n```rust\nfn a() {}\n\nfn b() {}\n";
        let cut = find_safe_freeze_boundary(open_fence);
        assert_eq!(&open_fence[..cut], "Intro\n\n");

        let open_math = "Intro\n\n$$\na + b\n\nc + d\n";
        let cut_math = find_safe_freeze_boundary(open_math);
        assert_eq!(&open_math[..cut_math], "Intro\n\n");
    }

    #[test]
    fn streaming_rewinds_when_a_late_reference_definition_changes_a_frozen_prefix() {
        STREAMING_CACHE.with(|cell| *cell.borrow_mut() = StreamingCache::default());

        let prefix = "A [reference].\n\nA middle paragraph.\n\nA final paragraph.";
        let before_definition = layout_streaming(prefix, 420.0, false);
        assert_eq!(before_definition.links.len(), 0);
        assert!(!STREAMING_CACHE.with(|cell| cell.borrow().frozen_source.is_empty()));

        let source = format!("{prefix}\n\n[reference]: https://example.com");
        let streamed = layout_streaming(&source, 420.0, false);
        let expected = build(&source, 420.0, false, rich::prefs());

        assert_eq!(streamed.links.len(), expected.links.len());
        assert!(streamed
            .links
            .iter()
            .any(|link| link.target == "https://example.com"));
    }

    #[test]
    fn streaming_keeps_an_unclosed_inline_math_delimiter_mutable() {
        STREAMING_CACHE.with(|cell| *cell.borrow_mut() = StreamingCache::default());

        let source = "Intro\n\nFormula begins with \\(x\n\nMiddle paragraph.\n\nFinal paragraph.";
        assert_eq!(find_safe_freeze_boundary(source), 0);
        let _ = layout_streaming(source, 420.0, false);
        assert!(STREAMING_CACHE.with(|cell| cell.borrow().frozen_source.is_empty()));

        let completed = format!("{source}\\)");
        assert_eq!(find_safe_freeze_boundary(&completed), 0);
        let streamed = layout_streaming(&completed, 420.0, false);
        let expected = build(&completed, 420.0, false, rich::prefs());
        let streamed_items = format!("{:?}", streamed.items.iter().collect::<Vec<_>>());
        let expected_items = format!("{:?}", expected.items.iter().collect::<Vec<_>>());
        assert_eq!(streamed_items, expected_items);
    }

    #[test]
    fn code_math_closer_does_not_close_a_streaming_math_opener() {
        let source = "Intro\n\nFormula starts \\(x\n\n```text\n\\)\n```\n\nNext paragraph.";
        assert_eq!(find_safe_freeze_boundary(source), 0);
    }

    #[test]
    fn streaming_anchors_use_normalized_prefix_offsets() {
        STREAMING_CACHE.with(|cell| *cell.borrow_mut() = StreamingCache::default());

        let prefix = "Formula: \\(x\\)\n\n\\[\ny\n\\]\n\n";
        let mut source = String::from(prefix);
        let _ = layout_streaming(&source, 420.0, false);
        source.push_str("Second paragraph.\n\n");
        let _ = layout_streaming(&source, 420.0, false);

        let normalized_prefix_len = normalize_math_delimiters(prefix).len();
        assert_eq!(
            STREAMING_CACHE.with(|cell| cell.borrow().frozen_normalized_len),
            normalized_prefix_len
        );

        source.push_str("```mochi-interactive\nDemo\n```\n\nFinal paragraph.");
        let streamed = layout_streaming(&source, 420.0, false);
        let expected = build(&source, 420.0, false, rich::prefs());

        assert_eq!(streamed.embeds.len(), expected.embeds.len());
        assert!(!streamed.embeds.is_empty());
        assert_eq!(streamed.embeds[0].anchor, expected.embeds[0].anchor);
    }

    #[test]
    #[ignore = "manual AI streaming benchmark; run in release with --ignored --nocapture"]
    fn bench_ai_streaming_incremental_vs_full() {
        let mut full = String::new();
        for i in 0..40 {
            full.push_str(&format!(
                "## Section {i}\n\nParagraph {i} with **bold**, *italic*, and `code_{i}`.\n\n```rust\nfn step_{i}(v: usize) -> usize {{ v + {i} }}\n```\n\n"
            ));
        }
        let step_bytes = (full.len() / 200).max(16);
        let mut cuts = Vec::new();
        let mut pos = 0;
        while pos < full.len() {
            pos = (pos + step_bytes).min(full.len());
            while pos < full.len() && !full.is_char_boundary(pos) {
                pos += 1;
            }
            cuts.push(pos);
        }

        let t0 = std::time::Instant::now();
        for &end in &cuts {
            let _ = build(&full[..end], 520.0, false, rich::prefs());
        }
        let full_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = std::time::Instant::now();
        for &end in &cuts {
            let _ = layout_streaming(&full[..end], 520.0, false);
        }
        let inc_ms = t1.elapsed().as_secs_f64() * 1000.0;

        println!(
            "AI streaming ({} chunks, {} bytes): full={:.2} ms, incremental={:.2} ms, speedup={:.2}x",
            cuts.len(),
            full.len(),
            full_ms,
            inc_ms,
            full_ms / inc_ms.max(0.001)
        );
        assert!(inc_ms < full_ms);
    }
}

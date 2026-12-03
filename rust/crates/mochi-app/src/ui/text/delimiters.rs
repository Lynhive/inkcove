use std::ops::Range;

use super::Emphasis;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marker {
    Star,
    Underscore,
    Tilde,
    Equal,
}

impl Marker {
    fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            b'*' => Some(Self::Star),
            b'_' => Some(Self::Underscore),
            b'~' => Some(Self::Tilde),
            b'=' => Some(Self::Equal),
            _ => None,
        }
    }

    fn family(self) -> usize {
        match self {
            Self::Star => 0,
            Self::Underscore => 1,
            Self::Tilde => 2,
            Self::Equal => 3,
        }
    }

    fn emphasis(self, matched: usize) -> Emphasis {
        match self {
            Self::Star | Self::Underscore => match matched {
                1 => Emphasis::Italic,
                2 => Emphasis::Bold,
                _ => unreachable!("emphasis matches consume one or two markers"),
            },
            Self::Tilde => Emphasis::Styled {
                fg: None,
                bg: None,
                flags: 8,
            },
            Self::Equal => Emphasis::Styled {
                fg: None,
                bg: Some(super::super::styles::MARK_BACKGROUND),
                flags: 0,
            },
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct DelimiterRun {
    marker: Marker,
    start: usize,
    end: usize,
    len: usize,
    can_open: bool,
    can_close: bool,
}

#[derive(Debug, Clone, Copy)]
struct MatchedSpan {
    start: usize,
    body_start: usize,
    body_end: usize,
    end: usize,
    emphasis: Emphasis,
}

#[derive(Debug)]
struct OpenRun {
    start: usize,
    remaining: usize,
}

/// Line-wide index of emphasis, strikethrough, and highlight delimiters.
///
/// Positions are absolute UTF-8 byte offsets into the line passed to the
/// constructor. Pairing happens once so recursive inline parsing can query the
/// same index without rescanning the remaining source at every marker.
#[derive(Debug, Default)]
pub(super) struct Delimiters {
    range: Range<usize>,
    matches: Vec<MatchedSpan>,
}

impl Delimiters {
    /// Index the entire line. This convenience constructor is mainly useful in
    /// focused parser tests; production callers should use `in_range` so
    /// opaque inline tokens are excluded from matching.
    #[cfg(test)]
    pub(super) fn new(line: &str) -> Self {
        Self::in_range(line, 0..line.len(), &[])
    }

    /// Index delimiters in `range`, ignoring complete opaque token ranges.
    /// All ranges and positions use global byte offsets into `line`.
    pub(super) fn in_range(line: &str, range: Range<usize>, protected: &[Range<usize>]) -> Self {
        if range.start > range.end
            || range.end > line.len()
            || !line.is_char_boundary(range.start)
            || !line.is_char_boundary(range.end)
        {
            return Self::default();
        }

        let runs = scan_runs(line, &range, protected);
        let matches = pair_runs(&runs);
        Self { range, matches }
    }

    /// Return the body and full span for an opener at `start`, if its matching
    /// closer fits entirely before the current scope's exclusive `limit`.
    pub(super) fn span(
        &self,
        start: usize,
        limit: usize,
    ) -> Option<(usize, usize, usize, Emphasis)> {
        if limit < start || start < self.range.start || limit > self.range.end {
            return None;
        }

        let index = self
            .matches
            .binary_search_by_key(&start, |span| span.start)
            .ok()?;
        let matched = self.matches[index];
        (matched.end <= limit).then_some((
            matched.body_start,
            matched.body_end,
            matched.end,
            matched.emphasis,
        ))
    }
}

fn scan_runs(line: &str, range: &Range<usize>, protected: &[Range<usize>]) -> Vec<DelimiterRun> {
    let bytes = line.as_bytes();
    let mut runs = Vec::new();
    let mut at = range.start;
    let mut protected_index = 0;

    while at < range.end {
        advance_protected(protected, &mut protected_index, at);
        if let Some(token) = protected.get(protected_index) {
            if token.start <= at && at < token.end {
                at = token.end.min(range.end);
                continue;
            }
        }

        // Markdown backslash escapes quote exactly one following ASCII
        // punctuation character. Skipping the pair handles odd and even runs
        // of backslashes without rescanning later markers.
        if bytes[at] == b'\\' && at + 1 < range.end && bytes[at + 1].is_ascii_punctuation() {
            at += 2;
            continue;
        }

        let Some(marker) = Marker::from_byte(bytes[at]) else {
            at += char_len(bytes[at]);
            continue;
        };

        let start = at;
        while at < range.end && bytes[at] == bytes[start] {
            at += 1;
        }
        let end = at;
        if intersects_protected(protected, start..end) {
            continue;
        }

        let before = (start > range.start)
            .then(|| line[range.start..start].chars().next_back())
            .flatten();
        let after = (end < range.end)
            .then(|| line[end..range.end].chars().next())
            .flatten();
        let (can_open, can_close) = flanking(marker, before, after);
        runs.push(DelimiterRun {
            marker,
            start,
            end,
            len: end - start,
            can_open,
            can_close,
        });
    }

    runs
}

fn pair_runs(runs: &[DelimiterRun]) -> Vec<MatchedSpan> {
    let mut spans = Vec::new();
    let mut entries = Vec::<OpenRun>::new();
    // The opener stacks are split by marker, whether an opener can also close,
    // and the original run length modulo three. That makes rule-of-three skips
    // constant time even for a line containing many unmatched markers.
    let mut openers: [[Vec<usize>; 6]; 4] =
        std::array::from_fn(|_| std::array::from_fn(|_| Vec::new()));
    let mut pending_highlight: Option<usize> = None;

    for (run_index, run) in runs.iter().enumerate() {
        match run.marker {
            Marker::Equal => {
                // Highlight is a non-nesting pair: the next unescaped `==`
                // must be a valid closer. An invalid pair is a barrier.
                if run.len >= 2 {
                    let prior = pending_highlight.take();
                    if run.len == 2 {
                        if let Some(opener) = prior {
                            let open = runs[opener];
                            if run.can_close && open.end < run.start {
                                spans.push(MatchedSpan {
                                    start: open.start,
                                    body_start: open.end,
                                    body_end: run.start,
                                    end: run.end,
                                    emphasis: Marker::Equal.emphasis(2),
                                });
                            }
                        }
                        if run.can_open {
                            pending_highlight = Some(run_index);
                        }
                    }
                }
            }
            Marker::Star | Marker::Underscore | Marker::Tilde => {
                let supported = match run.marker {
                    Marker::Star | Marker::Underscore => (1..=3).contains(&run.len),
                    Marker::Tilde => run.len == 2,
                    Marker::Equal => false,
                };
                let family = run.marker.family();
                if !supported {
                    // Keep a pathological run literal and stop earlier runs
                    // from reaching through it to find a later partner.
                    if run.len > 3 {
                        openers[family] = std::array::from_fn(|_| Vec::new());
                    }
                    continue;
                }

                let mut close_remaining = run.len;
                let mut close_consumed = 0;
                if run.can_close {
                    while close_remaining > 0 {
                        let Some(opener_index) = latest_opener(family, run, &mut openers, &entries)
                        else {
                            break;
                        };
                        let opener = &mut entries[opener_index];
                        let matched = match run.marker {
                            Marker::Star | Marker::Underscore => {
                                if opener.remaining >= 2 && close_remaining >= 2 {
                                    2
                                } else {
                                    1
                                }
                            }
                            Marker::Tilde => {
                                if opener.remaining >= 2 && close_remaining >= 2 {
                                    2
                                } else {
                                    break;
                                }
                            }
                            Marker::Equal => unreachable!(),
                        };

                        let open_chunk_start = opener.start + opener.remaining - matched;
                        let open_chunk_end = opener.start + opener.remaining;
                        let close_chunk_start = run.start + close_consumed;
                        let close_chunk_end = close_chunk_start + matched;
                        spans.push(MatchedSpan {
                            start: open_chunk_start,
                            body_start: open_chunk_end,
                            body_end: close_chunk_start,
                            end: close_chunk_end,
                            emphasis: run.marker.emphasis(matched),
                        });

                        opener.remaining -= matched;
                        close_remaining -= matched;
                        close_consumed += matched;
                    }
                }

                // A closer can only become an opener if delimiter characters
                // remain after closing. Fully consumed closing markers must
                // never be reused by the following text.
                if run.can_open && close_remaining > 0 {
                    let index = entries.len();
                    entries.push(OpenRun {
                        start: run.start + close_consumed,
                        remaining: close_remaining,
                    });
                    let bucket = opener_bucket(run.can_close, run.len);
                    openers[family][bucket].push(index);
                }
            }
        }
    }

    spans.sort_unstable_by_key(|span| span.start);
    spans
}

fn latest_opener(
    family: usize,
    closer: &DelimiterRun,
    openers: &mut [[Vec<usize>; 6]; 4],
    entries: &[OpenRun],
) -> Option<usize> {
    let mut latest: Option<usize> = None;
    for bucket in 0..6 {
        let opener_can_close = bucket >= 3;
        let opener_mod = bucket % 3;
        if matches!(closer.marker, Marker::Star | Marker::Underscore)
            && (closer.can_open || opener_can_close)
            && (opener_mod + closer.len % 3) % 3 == 0
            && (opener_mod != 0 || closer.len % 3 != 0)
        {
            continue;
        }

        let stack = &mut openers[family][bucket];
        while stack
            .last()
            .is_some_and(|index| entries[*index].remaining == 0)
        {
            stack.pop();
        }
        if let Some(index) = stack.last().copied() {
            if latest.is_none_or(|best| index > best) {
                latest = Some(index);
            }
        }
    }
    latest
}

fn opener_bucket(can_close: bool, original_len: usize) -> usize {
    usize::from(can_close) * 3 + original_len % 3
}

fn advance_protected(protected: &[Range<usize>], index: &mut usize, at: usize) {
    while protected.get(*index).is_some_and(|token| token.end <= at) {
        *index += 1;
    }
}

fn intersects_protected(protected: &[Range<usize>], range: Range<usize>) -> bool {
    let index = protected.partition_point(|token| token.end <= range.start);
    protected
        .get(index)
        .is_some_and(|token| token.start < range.end)
}

fn char_len(first: u8) -> usize {
    match first {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

fn flanking(marker: Marker, before: Option<char>, after: Option<char>) -> (bool, bool) {
    let before_whitespace = before.is_none_or(char::is_whitespace);
    let after_whitespace = after.is_none_or(char::is_whitespace);

    if matches!(marker, Marker::Tilde | Marker::Equal) {
        // The highlight and strikethrough extensions use whitespace-only
        // flanking; punctuation next to a marker does not prevent a match.
        return (!after_whitespace, !before_whitespace);
    }

    let before_punctuation = before.is_some_and(is_unicode_punctuation_or_symbol);
    let after_punctuation = after.is_some_and(is_unicode_punctuation_or_symbol);
    let left_flanking =
        !after_whitespace && (!after_punctuation || before_whitespace || before_punctuation);
    let right_flanking =
        !before_whitespace && (!before_punctuation || after_whitespace || after_punctuation);

    if marker == Marker::Underscore {
        (
            left_flanking && (!right_flanking || before_punctuation),
            right_flanking && (!left_flanking || after_punctuation),
        )
    } else {
        (left_flanking, right_flanking)
    }
}

fn is_unicode_punctuation_or_symbol(ch: char) -> bool {
    if ch.is_ascii() {
        return ch.is_ascii_punctuation();
    }
    if ch.is_alphanumeric() {
        return false;
    }

    static PUNCTUATION_OR_SYMBOL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = PUNCTUATION_OR_SYMBOL.get_or_init(|| {
        // The editor treats pictographs as visible text in unspaced runs, so
        // the closing stars in **中😀**尾 have the same caret stops as **中文**尾.
        regex::Regex::new(r"\A[[\p{P}\p{S}]--\p{Extended_Pictographic}]\z")
            .expect("static Unicode category regex")
    });
    let mut buffer = [0; 4];
    pattern.is_match(ch.encode_utf8(&mut buffer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_basic_nested_and_mixed_emphasis_with_absolute_offsets() {
        let source = "**bold _italic_ text**";
        let delimiters = Delimiters::new(source);
        let outer = delimiters.span(0, source.len()).unwrap();
        assert_eq!(outer, (2, source.len() - 2, source.len(), Emphasis::Bold));

        let inner_start = source.find('_').unwrap();
        let inner = delimiters.span(inner_start, source.len() - 2).unwrap();
        assert_eq!(
            inner,
            (
                inner_start + 1,
                source.rfind('_').unwrap(),
                source.rfind('_').unwrap() + 1,
                Emphasis::Italic
            )
        );

        for (source, inner_start, outer_emphasis, inner_emphasis) in [
            (
                "**outer *inner***",
                "**outer ".len(),
                Emphasis::Bold,
                Emphasis::Italic,
            ),
            (
                "*outer **inner***",
                "*outer ".len(),
                Emphasis::Italic,
                Emphasis::Bold,
            ),
        ] {
            let delimiters = Delimiters::new(source);
            let outer = delimiters.span(0, source.len()).unwrap();
            assert_eq!(outer.3, outer_emphasis);
            assert_eq!(outer.2, source.len());
            let inner_start = if inner_emphasis == Emphasis::Italic {
                source[inner_start..].find('*').unwrap() + inner_start
            } else {
                source[inner_start..].find("**").unwrap() + inner_start
            };
            let inner = delimiters.span(inner_start, outer.1).unwrap();
            assert_eq!(inner.3, inner_emphasis);
            assert_eq!(inner.2, outer.1);
        }

        let triple = "***both***";
        let delimiters = Delimiters::new(triple);
        let outer = delimiters.span(0, triple.len()).unwrap();
        assert_eq!(outer.3, Emphasis::Italic);
        assert_eq!(delimiters.span(outer.0, outer.1).unwrap().3, Emphasis::Bold);
    }

    #[test]
    fn applies_commonmark_flanking_for_whitespace_cjk_and_underscores() {
        assert!(Delimiters::new("* text*").span(0, 7).is_none());
        assert!(Delimiters::new("*text *").span(0, 7).is_none());

        let cjk = "中文*斜体*中文";
        assert_eq!(
            Delimiters::new(cjk)
                .span("中文".len(), cjk.len())
                .unwrap()
                .3,
            Emphasis::Italic
        );

        let intraword = "foo_bar_baz";
        assert!(Delimiters::new(intraword)
            .span(3, intraword.len())
            .is_none());

        let punctuated = "（_斜体_）";
        assert_eq!(
            Delimiters::new(punctuated)
                .span("（".len(), punctuated.len())
                .unwrap()
                .3,
            Emphasis::Italic
        );
    }

    #[test]
    fn rule_of_three_rejects_a_false_emphasis_pair() {
        let source = "a*foo**";
        assert!(Delimiters::new(source).span(1, source.len()).is_none());
    }

    #[test]
    fn escaped_and_protected_delimiters_do_not_pair() {
        for source in [r"\*literal*", r"*literal\*"] {
            assert!(Delimiters::new(source).span(0, source.len()).is_none());
        }

        let source = "**a `**` b**";
        let code_start = source.find('`').unwrap();
        let code_end = source.rfind('`').unwrap() + 1;
        let delimiters = Delimiters::in_range(source, 0..source.len(), &[code_start..code_end]);
        assert_eq!(
            delimiters.span(0, source.len()),
            Some((2, source.len() - 2, source.len(), Emphasis::Bold))
        );
    }

    #[test]
    fn bounds_matches_to_the_recursive_scope() {
        let source = "**outer**";
        let delimiters = Delimiters::new(source);
        assert!(delimiters.span(0, source.len() - 1).is_none());
        assert_eq!(
            delimiters.span(0, source.len()),
            Some((2, source.len() - 2, source.len(), Emphasis::Bold))
        );

        let scoped = "a_foo_b";
        let delimiters = Delimiters::in_range(scoped, 1..6, &[]);
        assert_eq!(delimiters.span(1, 6), Some((2, 5, 6, Emphasis::Italic)));
    }

    #[test]
    fn highlight_requires_the_next_unescaped_pair_to_be_a_valid_close() {
        let source = "==one == two==";
        assert!(Delimiters::new(source).span(0, source.len()).is_none());

        let source = "a==marked==b";
        assert_eq!(
            Delimiters::new(source).span(1, source.len()).unwrap().3,
            Emphasis::Styled {
                fg: None,
                bg: Some(super::super::super::styles::MARK_BACKGROUND),
                flags: 0,
            }
        );
    }

    #[test]
    fn matches_highlight_and_strikethrough_with_their_styles() {
        let highlight = "==marked==";
        assert_eq!(
            Delimiters::new(highlight).span(0, highlight.len()).unwrap(),
            (
                2,
                highlight.len() - 2,
                highlight.len(),
                Emphasis::Styled {
                    fg: None,
                    bg: Some(super::super::super::styles::MARK_BACKGROUND),
                    flags: 0,
                }
            )
        );

        assert_eq!(
            Delimiters::new("~~removed~~")
                .span(0, "~~removed~~".len())
                .unwrap()
                .3,
            Emphasis::Styled {
                fg: None,
                bg: None,
                flags: 8,
            }
        );
        assert!(Delimiters::new("a~~removed~~b")
            .span(1, "a~~removed~~b".len())
            .is_some());
    }

    #[test]
    fn oversized_delimiter_runs_remain_literal_and_bounded() {
        let source = format!("{}body{}", "*".repeat(128), "*".repeat(128));
        assert!(Delimiters::new(&source).span(0, source.len()).is_none());
        assert!(Delimiters::new("****body****")
            .span(0, "****body****".len())
            .is_none());
    }
}

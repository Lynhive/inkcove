use super::{layout, LiveLayout};
use crate::ui::editor_preferences::{self, Preferences};

const WIDTH: f32 = 600.0;
const EXPECTED_EDITS: usize = 1_960;

const CONTEXTS: [&str; 10] = [
    "§",
    "段落\n§\n---",
    "上一段\n§\n下一段",
    "标题\n§",
    "§\n---",
    "§\n===",
    "\\[\nx\n§",
    "<!--\n第一行\n§",
    "列 | 表\n§\n1 | 2",
    "§\n\np [![x](p.png)](https://example.com)",
];

const PATTERNS: [&str; 22] = [
    "# 标题",
    "##\t标题",
    "- 项",
    "1. 列表",
    "- [ ] 任务",
    "> 引用",
    "---",
    "===",
    "***",
    "___",
    "--- \t",
    "```rs",
    "~~~",
    "$$",
    "\\]",
    "-->",
    "备注 -->",
    "| - | - |",
    "`码`",
    "**粗**",
    "[链接](x)",
    "[id]: y",
];

struct RestorePreferences(Preferences);

impl Drop for RestorePreferences {
    fn drop(&mut self) {
        editor_preferences::set(self.0.clone());
    }
}

fn compare_accepted_edit(live: &mut LiveLayout, after: &str, case: &str) -> bool {
    let before = live.source().to_owned();
    let accepted = live.update_inline(after, WIDTH);
    let full = layout(after, None, WIDTH, &|_| None);
    if !accepted {
        *live = full;
        return false;
    }

    let context = format!("{case}, before={before:?}, after={after:?}");
    assert_eq!(live.source(), after, "source: {context}");
    assert_eq!(live.parsed, full.parsed, "parsed: {context}");
    assert_eq!(
        live.layout.lines.len(),
        full.layout.lines.len(),
        "line count: {context}"
    );
    for (index, (actual, expected)) in live.layout.lines.iter().zip(&full.layout.lines).enumerate()
    {
        assert!(
            (actual.y - expected.y).abs() < 0.001,
            "line {index} y: {context}; actual={}, expected={}",
            actual.y,
            expected.y
        );
        // Compare every line field, including source ranges, runs, styles and
        // inline image descriptors; only accumulated vertical rounding may vary.
        let mut normalized = actual.clone();
        normalized.y = expected.y;
        assert_eq!(&normalized, expected, "line {index}: {context}");
    }
    assert!(
        (live.layout.height - full.layout.height).abs() < 0.01,
        "height: {context}; actual={}, expected={}",
        live.layout.height,
        full.layout.height
    );
    assert_eq!(
        live.layout.headings.len(),
        full.layout.headings.len(),
        "heading count: {context}"
    );
    for (index, (actual, expected)) in live
        .layout
        .headings
        .iter()
        .zip(&full.layout.headings)
        .enumerate()
    {
        assert!(
            (actual.y - expected.y).abs() < 0.001,
            "heading {index} y: {context}"
        );
        let mut normalized = actual.clone();
        normalized.y = expected.y;
        assert_eq!(&normalized, expected, "heading {index}: {context}");
    }
    assert_eq!(
        live.layout.table_widths, full.layout.table_widths,
        "table widths: {context}"
    );
    assert_eq!(
        live.layout.table_alignments, full.layout.table_alignments,
        "table alignments: {context}"
    );
    assert_eq!(
        live.layout.table_references, full.layout.table_references,
        "table references: {context}"
    );
    true
}

#[test]
fn accepted_inline_edits_match_full_layout_across_markdown_contexts() {
    let _restore = RestorePreferences(editor_preferences::current());
    editor_preferences::set(Preferences::default());

    let mut edits = 0;
    let mut accepted = 0;
    for (context_index, template) in CONTEXTS.iter().enumerate() {
        for pattern in PATTERNS {
            let mut ends = vec![0];
            ends.extend(pattern.char_indices().map(|(at, ch)| at + ch.len_utf8()));
            let before = template.replace('§', "");
            let mut live = layout(&before, None, WIDTH, &|_| None);
            for (direction, prefixes) in [
                ("insert", ends.iter().copied().skip(1).collect::<Vec<_>>()),
                (
                    "delete",
                    ends.iter().rev().copied().skip(1).collect::<Vec<_>>(),
                ),
            ] {
                for (step, end) in prefixes.into_iter().enumerate() {
                    let after = template.replace('§', &pattern[..end]);
                    let case = format!(
                        "context={context_index} {template:?}, pattern={pattern:?}, \
                         direction={direction}, step={step}"
                    );
                    accepted += usize::from(compare_accepted_edit(&mut live, &after, &case));
                    edits += 1;
                }
            }
        }
    }
    assert_eq!(
        edits, EXPECTED_EDITS,
        "keep the differential matrix bounded"
    );
    assert!(accepted > 0, "the matrix must exercise incremental reflow");
    assert!(
        accepted < edits,
        "the matrix must exercise full-parse fallback"
    );
}

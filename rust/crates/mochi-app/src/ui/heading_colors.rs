//! 标题颜色保存在伴生文件；锚点只在标题之间匹配，不向正文回退。
use super::{
    block_markers,
    document::{self, Block},
    rich::Mapping,
};
use mochi_core::sidecars::{CommentAnchor, HeadingColor};
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

/// `index` 是输入颜色列表中的位置，`start` 是当前标题的源码起点。
#[derive(Debug, Clone)]
pub struct ResolvedColor {
    pub index: usize,
    pub start: usize,
    pub anchor: CommentAnchor,
}

#[derive(Debug, Clone)]
pub struct Migration {
    pub source: String,
    pub colors: Vec<HeadingColor>,
}

struct Heading {
    start: usize,
    end: usize,
    level: u8,
    text: String,
    normalized: String,
    context: String,
    duplicates: usize,
    total_duplicates: usize,
    heading_count: usize,
}

fn headings(source: &str, parsed: &document::Parsed) -> Vec<Heading> {
    let mut headings: Vec<_> = parsed
        .blocks
        .iter()
        .filter(|block| {
            matches!(
                block.block,
                Block::Heading { .. } | Block::Aligned { level: 1..=6, .. }
            )
        })
        .map(|block| {
            let text = Mapping::block_text_with_references(block, source, &parsed.references);
            let normalized = normalize(&text);
            Heading {
                start: block.start,
                end: block.end,
                level: match block.block {
                    Block::Heading { level, .. } | Block::Aligned { level, .. } => level,
                    _ => unreachable!(),
                },
                text,
                normalized,
                context: String::new(),
                duplicates: 0,
                total_duplicates: 0,
                heading_count: 0,
            }
        })
        .collect();
    let mut counts = HashMap::new();
    let mut total_counts = HashMap::new();
    for heading in &headings {
        *counts
            .entry((heading.level, heading.normalized.clone()))
            .or_insert(0) += 1;
        *total_counts.entry(heading.normalized.clone()).or_insert(0) += 1;
    }
    let heading_count = headings.len();
    for index in 0..headings.len() {
        let next = headings
            .get(index + 1)
            .map_or(source.len(), |heading| heading.start);
        let heading = &mut headings[index];
        // 附随正文只用于辨认同名标题；不把相邻标题当成自己的上下文。
        let mut context = String::new();
        let mut count = 0;
        for word in source[heading.end..next].split_whitespace() {
            if !context.is_empty() {
                context.push(' ');
                count += 1;
            }
            for ch in word.chars() {
                if count >= 256 {
                    break;
                }
                context.push(ch);
                count += 1;
            }
            if count >= 256 {
                break;
            }
        }
        heading.context = context;
        heading.duplicates = counts[&(heading.level, heading.normalized.clone())];
        heading.total_duplicates = total_counts[&heading.normalized];
        heading.heading_count = heading_count;
    }
    headings
}

fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn anchor(heading: &Heading, index: usize) -> Option<CommentAnchor> {
    if heading.normalized.is_empty() {
        return None;
    }
    Some(CommentAnchor {
        kind: format!(
            "headingColor:{}:{}:{}:{}",
            heading.level, heading.duplicates, heading.total_duplicates, heading.heading_count
        ),
        selected_text: heading.text.clone(),
        block_text: heading.text.clone(),
        block_type: "heading".into(),
        block_index: index as i64,
        start_offset: 0,
        end_offset: heading.text.encode_utf16().count() as i64,
        prefix: String::new(),
        // headingColor 锚点覆盖完整标题，suffix 留给其后正文的身份上下文。
        suffix: heading.context.clone(),
    })
}

/// `heading_index` 与大纲一致，只计普通标题和 level 为 1..=6 的对齐标题。
pub fn create(source: &str, heading_index: usize) -> Option<CommentAnchor> {
    let parsed = document::parse_ranged(source);
    anchor(headings(source, &parsed).get(heading_index)?, heading_index)
}

fn distance(index: usize, anchor: &CommentAnchor) -> u128 {
    (index as i128 - i128::from(anchor.block_index)).unsigned_abs()
}

struct AnchorMetadata {
    level: u8,
    duplicates: usize,
    total_duplicates: Option<usize>,
    heading_count: Option<usize>,
}

fn metadata(anchor: &CommentAnchor) -> Option<AnchorMetadata> {
    let mut parts = anchor.kind.strip_prefix("headingColor:")?.split(':');
    let level = parts.next()?.parse().ok()?;
    let count = parts.next()?.parse().ok()?;
    let total_duplicates = parts.next().map(str::parse).transpose().ok()?;
    let heading_count = parts.next().map(str::parse).transpose().ok()?;
    ((1..=6).contains(&level)
        && count > 0
        && total_duplicates.is_none_or(|total| total >= count)
        && heading_count.is_none_or(|total| total >= total_duplicates.unwrap_or(count))
        && parts.next().is_none())
    .then_some(AnchorMetadata {
        level,
        duplicates: count,
        total_duplicates,
        heading_count,
    })
}

fn compatible(anchor: &CommentAnchor, heading: &Heading) -> bool {
    metadata(anchor).is_none_or(|metadata| metadata.level == heading.level)
}

fn unique_context(anchor: &CommentAnchor, heading: &Heading, headings: &[Heading]) -> bool {
    !anchor.suffix.is_empty()
        && anchor.suffix == heading.context
        && headings
            .iter()
            .filter(|candidate| {
                candidate.level == heading.level
                    && candidate.normalized == heading.normalized
                    && candidate.context == heading.context
            })
            .count()
            == 1
}

fn unambiguous_exact(anchor: &CommentAnchor, heading: &Heading, headings: &[Heading]) -> bool {
    let Some(metadata) = metadata(anchor) else {
        return true;
    };
    if metadata.duplicates <= heading.duplicates {
        return true;
    }
    // 旧同名标题减少时，序号不足以证明剩下的是哪个。只有独有且未变的
    // 附随正文能让颜色留在存活的标题上；删掉的标题保持未解析。
    unique_context(anchor, heading, headings)
}

/// 对一组同名标题按原顺序配对。标题数量变化时只跳过较长一侧的成员，
/// 保证两个颜色不会落到同一个标题，也不会因距离相同而交叉交换。
fn pair_exact(
    old: &[usize],
    new: &[usize],
    colors: &[HeadingColor],
    assigned: &mut [Option<usize>],
    used: &mut [bool],
) {
    if old.len() <= new.len() {
        let mut next = 0;
        for (position, &color_index) in old.iter().enumerate() {
            let last = new.len() - (old.len() - position);
            let chosen = (next..=last)
                .min_by_key(|&at| distance(new[at], &colors[color_index].anchor))
                .unwrap();
            assigned[color_index] = Some(new[chosen]);
            used[new[chosen]] = true;
            next = chosen + 1;
        }
    } else {
        let mut next = 0;
        for (position, &heading_index) in new.iter().enumerate() {
            let last = old.len() - (new.len() - position);
            let chosen = (next..=last)
                .min_by_key(|&at| distance(heading_index, &colors[old[at]].anchor))
                .unwrap();
            assigned[old[chosen]] = Some(heading_index);
            used[heading_index] = true;
            next = chosen + 1;
        }
    }
}

fn dice(a: &str, b: &str) -> f64 {
    let a: Vec<_> = a.encode_utf16().collect();
    let b: Vec<_> = b.encode_utf16().collect();
    if a == b {
        return 1.0;
    }
    if a.len() < 2 || b.len() < 2 {
        return 0.0;
    }
    let mut pairs = HashMap::new();
    for pair in a.windows(2) {
        *pairs.entry((pair[0], pair[1])).or_insert(0usize) += 1;
    }
    let mut hits = 0;
    for pair in b.windows(2) {
        if let Some(count) = pairs.get_mut(&(pair[0], pair[1])) {
            if *count > 0 {
                *count -= 1;
                hits += 1;
            }
        }
    }
    2.0 * hits as f64 / (a.len() + b.len() - 2) as f64
}

fn similarity(a: &str, b: &str) -> Option<f64> {
    let score = dice(a, b);
    if score >= 0.45 {
        return Some(score);
    }
    // 两字中文标题改一个字时没有公共二元组；按字符补充这类短标题。
    // 长标题不能仅靠常见字母的重排保留颜色。
    let a: Vec<_> = a.chars().filter(|ch| !ch.is_whitespace()).collect();
    let b: Vec<_> = b.chars().filter(|ch| !ch.is_whitespace()).collect();
    if !(2..=4).contains(&a.len())
        || !(2..=4).contains(&b.len())
        || a.iter().all(char::is_ascii)
        || b.iter().all(char::is_ascii)
    {
        return None;
    }
    let mut chars = HashMap::new();
    for &ch in &a {
        *chars.entry(ch).or_insert(0usize) += 1;
    }
    let mut hits = 0;
    for ch in &b {
        if let Some(count) = chars.get_mut(ch) {
            if *count > 0 {
                *count -= 1;
                hits += 1;
            }
        }
    }
    let score = 2.0 * hits as f64 / (a.len() + b.len()) as f64;
    (score >= 0.5 && hits >= a.len().max(b.len()) - 1).then_some(score)
}

/// 借用现有解析结果，一次解析一批颜色。原序号只用于候选排序，
/// 没有文字相似度的标题绝不会因为占据旧位置而继承颜色。
pub fn resolve(
    source: &str,
    parsed: &document::Parsed,
    colors: &[HeadingColor],
) -> Vec<ResolvedColor> {
    if colors.is_empty() {
        return Vec::new();
    }
    let headings = headings(source, parsed);
    let mut assigned = vec![None; colors.len()];
    let mut used = vec![false; headings.len()];
    let mut old_groups: BTreeMap<(Option<u8>, String), Vec<usize>> = BTreeMap::new();
    for (index, color) in colors.iter().enumerate() {
        if color.anchor.block_type != "heading" {
            continue;
        }
        let text = normalize(&color.anchor.block_text);
        if !text.is_empty() {
            old_groups
                .entry((metadata(&color.anchor).map(|metadata| metadata.level), text))
                .or_default()
                .push(index);
        }
    }
    for ((_, text), old) in &mut old_groups {
        old.sort_by_key(|&index| (colors[index].anchor.block_index, index));
        let eligible_old: Vec<_> = old
            .iter()
            .copied()
            .filter(|&color_index| {
                headings.iter().any(|heading| {
                    heading.normalized == *text
                        && compatible(&colors[color_index].anchor, heading)
                        && unambiguous_exact(&colors[color_index].anchor, heading, &headings)
                })
            })
            .collect();
        let new: Vec<_> = headings
            .iter()
            .enumerate()
            .filter(|(index, heading)| {
                !used[*index]
                    && heading.normalized == *text
                    && eligible_old.iter().any(|&color_index| {
                        compatible(&colors[color_index].anchor, heading)
                            && unambiguous_exact(&colors[color_index].anchor, heading, &headings)
                    })
            })
            .map(|(index, _)| index)
            .collect();
        // 先配对独有且未变的正文上下文，让整节移动的同名标题保留颜色。
        // 没有上下文佐证的其余成员再按原顺序处理。
        for &color_index in &eligible_old {
            if let Some(&heading_index) = new.iter().find(|&&heading_index| {
                !used[heading_index]
                    && unique_context(
                        &colors[color_index].anchor,
                        &headings[heading_index],
                        &headings,
                    )
            }) {
                assigned[color_index] = Some(heading_index);
                used[heading_index] = true;
            }
        }
        let old: Vec<_> = eligible_old
            .into_iter()
            .filter(|&index| assigned[index].is_none())
            .collect();
        let new: Vec<_> = new.into_iter().filter(|&index| !used[index]).collect();
        pair_exact(&old, &new, colors, &mut assigned, &mut used);
    }

    // 唯一标题只改层级时，完整文字仍能证明身份。旧文档和新文档都必须
    // 只有这一处同名标题，避免把已删除的 H2 颜色移到别处的同名 H1。
    for (color_index, color) in colors.iter().enumerate() {
        if assigned[color_index].is_some()
            || color.anchor.block_type != "heading"
            || metadata(&color.anchor).is_none_or(|metadata| metadata.total_duplicates != Some(1))
        {
            continue;
        }
        let text = normalize(&color.anchor.block_text);
        if let Some((heading_index, _)) = headings.iter().enumerate().find(|(index, heading)| {
            !used[*index] && heading.normalized == text && heading.total_duplicates == 1
        }) {
            assigned[color_index] = Some(heading_index);
            used[heading_index] = true;
        }
    }

    let mut candidates = Vec::new();
    for (color_index, color) in colors.iter().enumerate() {
        if assigned[color_index].is_some() || color.anchor.block_type != "heading" {
            continue;
        }
        // 标题总数减少时，旧文字消失更可能是删除。保留精确匹配，
        // 不再用相似标题猜测已消失标题的归属。
        if metadata(&color.anchor)
            .and_then(|metadata| metadata.heading_count)
            .is_some_and(|count| headings.len() < count)
        {
            continue;
        }
        let text = normalize(&color.anchor.block_text);
        if text.is_empty() {
            continue;
        }
        for (heading_index, heading) in headings.iter().enumerate() {
            if used[heading_index]
                || heading.normalized.is_empty()
                || !compatible(&color.anchor, heading)
                || (text == heading.normalized
                    && !unambiguous_exact(&color.anchor, heading, &headings))
            {
                continue;
            }
            if let Some(score) = similarity(&text, &heading.normalized) {
                candidates.push((color_index, heading_index, score));
            }
        }
    }
    candidates.sort_by(|a, b| {
        b.2.total_cmp(&a.2)
            .then_with(|| {
                distance(a.1, &colors[a.0].anchor).cmp(&distance(b.1, &colors[b.0].anchor))
            })
            .then_with(|| a.0.cmp(&b.0))
            .then_with(|| a.1.cmp(&b.1))
    });
    for (color_index, heading_index, _) in candidates {
        if assigned[color_index].is_none() && !used[heading_index] {
            assigned[color_index] = Some(heading_index);
            used[heading_index] = true;
        }
    }
    assigned
        .into_iter()
        .enumerate()
        .filter_map(|(index, heading_index)| {
            let heading_index = heading_index?;
            let heading = &headings[heading_index];
            Some(ResolvedColor {
                index,
                start: heading.start,
                anchor: anchor(heading, heading_index)?,
            })
        })
        .collect()
}

/// 仅迁移能证明属于旧颜色设置的独立标记；调用方负责备份和持久化顺序。
/// 任何其他 ID 提及（包括引用、代码、元数据）都使该 ID 保持原样。
pub fn migrate(source: &str, legacy: &BTreeMap<String, u32>) -> anyhow::Result<Option<Migration>> {
    if legacy.is_empty() {
        return Ok(None);
    }
    let parsed = document::parse_ranged(source);
    let original_headings = headings(source, &parsed);
    let mut removals: Vec<(Range<usize>, usize, u32)> = Vec::new();
    for range in block_markers::hidden_ranges(source) {
        let line = &source[range.clone()];
        if !block_markers::standalone(line) {
            continue;
        }
        let Some(id) = line
            .trim()
            .strip_prefix(mochi_blocks::model::BLOCK_MARKER_PREFIX)
            .and_then(|tail| tail.strip_suffix(mochi_blocks::model::BLOCK_MARKER_SUFFIX))
        else {
            continue;
        };
        let Some(&color) = legacy.get(id) else {
            continue;
        };
        if source.match_indices(id).take(2).count() != 1 {
            continue;
        }
        let Some(heading_index) = original_headings
            .iter()
            .position(|heading| heading.start == range.end && !heading.normalized.is_empty())
        else {
            continue;
        };
        removals.push((range, heading_index, color));
    }
    if removals.is_empty() {
        return Ok(None);
    }
    removals.sort_by_key(|(range, _, _)| range.start);
    let mut cleaned = String::with_capacity(source.len());
    let mut cursor = 0;
    for (range, _, _) in &removals {
        cleaned.push_str(&source[cursor..range.start]);
        cursor = range.end;
    }
    cleaned.push_str(&source[cursor..]);
    let parsed = document::parse_ranged(&cleaned);
    let cleaned_headings = headings(&cleaned, &parsed);
    let colors: Option<Vec<_>> = removals
        .iter()
        .map(|(_, heading_index, color)| {
            Some(HeadingColor {
                anchor: anchor(cleaned_headings.get(*heading_index)?, *heading_index)?,
                color: *color,
            })
        })
        .collect();
    let Some(colors) = colors else {
        return Ok(None);
    };
    Ok(Some(Migration {
        source: cleaned,
        colors,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "block_00000000-0000-4000-8000-000000000001";
    const ID_TWO: &str = "block_00000000-0000-4000-8000-000000000002";

    fn color(source: &str, index: usize, value: u32) -> HeadingColor {
        HeadingColor {
            anchor: create(source, index).unwrap(),
            color: value,
        }
    }

    fn resolved(source: &str, colors: &[HeadingColor]) -> Vec<ResolvedColor> {
        resolve(source, &document::parse_ranged(source), colors)
    }

    fn marker(id: &str) -> String {
        format!("<!-- mochi:block {id} -->")
    }

    #[test]
    fn colors_follow_unicode_headings_through_crlf_insertions_and_movement() {
        let source = "# 开始😀\r\n正文\r\n\r\n## 目标**标题**\r\n内容\r\n";
        let colors = vec![color(source, 1, 0xff123456)];
        assert_eq!(create(source, 0).unwrap().end_offset, 4);
        assert_eq!(colors[0].anchor.selected_text, "目标标题");
        assert_eq!(colors[0].anchor.end_offset, 4);
        for changed in [
            format!("# 新标题\r\n\r\n{source}"),
            "## 目标标题\n内容\n\n# 开始😀\n正文\n".into(),
            source.replace("目标**标题**", "目标新标题"),
        ] {
            let matches = resolved(&changed, &colors);
            assert_eq!(matches.len(), 1);
            assert!(changed[matches[0].start..].starts_with("## 目标"));
            assert_eq!(matches[0].anchor.block_type, "heading");
        }
    }

    #[test]
    fn duplicate_titles_retain_separate_colors_and_order_after_insertion() {
        let source = "# 同名\n正文甲\n\n# 同名\n正文乙\n";
        let colors = vec![color(source, 0, 1), color(source, 1, 2)];
        let changed = format!("# 前置\n\n{source}");
        let matches = resolved(&changed, &colors);
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].index, 0);
        assert_eq!(matches[1].index, 1);
        assert_eq!(matches[0].anchor.block_index, 1);
        assert_eq!(matches[1].anchor.block_index, 2);
        assert!(matches[0].start < matches[1].start);
    }

    #[test]
    fn duplicate_sections_follow_their_own_body_when_moved() {
        let source = "# 同名\n正文甲\n\n# 同名\n正文乙\n";
        let colors = vec![color(source, 0, 1), color(source, 1, 2)];
        let changed = "# 同名\n正文乙\n\n# 同名\n正文甲\n";
        let matches = resolved(changed, &colors);
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].index, 0);
        assert_eq!(matches[1].index, 1);
        assert!(matches[0].start > matches[1].start);
    }

    #[test]
    fn short_chinese_rename_is_retained_without_position_only_fallback() {
        let colors = vec![color("## 同名\n正文", 0, 1)];
        assert_eq!(resolved("## 改名\n正文", &colors).len(), 1);
        for changed in ["同名\n正文", "## 无关\n正文", "# Replacement\n同名"] {
            assert!(resolved(changed, &colors).is_empty(), "{changed}");
        }
    }

    #[test]
    fn middle_duplicate_rename_keeps_its_level_and_does_not_color_other_duplicates() {
        let source = "# 同名\n\n## 同名\n\n# 同名\n";
        let colors = vec![color(source, 1, 1)];
        let changed = "# 同名\n\n## 改名\n\n# 同名\n";
        let matches = resolved(changed, &colors);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].start, changed.find("## 改名").unwrap());
        assert!(resolved("# 同名\n\n# 同名\n", &colors).is_empty());
    }

    #[test]
    fn unique_title_keeps_color_after_heading_level_changes() {
        let colors = vec![color("# 开头\n\n## 唯一标题\n正文\n", 1, 1)];
        let changed = "# 开头\n\n### 唯一标题\n正文\n";
        let matches = resolved(changed, &colors);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].start, changed.find("### 唯一标题").unwrap());

        let duplicated = "# 同名\n\n## 同名\n";
        assert!(resolved("# 同名\n", &[color(duplicated, 1, 1)]).is_empty());
    }

    #[test]
    fn deleted_identical_title_is_not_reassigned_to_a_remaining_duplicate() {
        let source = "# 同名\n\n# 同名\n\n# 同名\n";
        let colors = vec![color(source, 1, 1)];
        assert!(resolved("# 同名\n\n# 同名\n", &colors).is_empty());
        let changed = "# 同名\n\n# 改名\n\n# 同名\n";
        assert_eq!(
            resolved(changed, &colors)[0].start,
            changed.find("# 改名").unwrap()
        );
    }

    #[test]
    fn surviving_duplicate_can_be_identified_by_its_unchanged_body() {
        let source = "# 同名\n正文甲\n\n# 同名\n正文乙\n";
        let colors = vec![color(source, 0, 1), color(source, 1, 2)];
        let changed = "# 同名\n正文乙\n";
        let matches = resolved(changed, &colors);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].index, 1);
    }

    #[test]
    fn deleted_heading_never_transfers_to_matching_paragraph_or_unrelated_title() {
        let colors = vec![color("# Deleted heading\n\n## Kept\n", 0, 1)];
        for changed in [
            "Deleted heading\n\n## Kept\n",
            "## Entirely new topic\n\n## Kept\n",
            "```markdown\n# Deleted heading\n```\n\n## Kept\n",
        ] {
            assert!(resolved(changed, &colors).is_empty(), "{changed}");
        }
    }

    #[test]
    fn deleting_heading_does_not_transfer_color_to_a_similar_remaining_title() {
        for (source, changed) in [
            ("## 同名\n\n## 命名\n", "## 命名\n"),
            ("## Roadmap\n\n## Roadmaps\n", "## Roadmaps\n"),
        ] {
            assert!(resolved(changed, &[color(source, 0, 1)]).is_empty());
        }
        let source = "## 同名\n\n## 其他\n";
        assert_eq!(resolved("## 同名\n", &[color(source, 0, 1)]).len(), 1);
    }

    #[test]
    fn aligned_heading_and_plain_heading_share_outline_ordinals() {
        let source = "<p style=\"text-align: center\">正文</p>\n<h2 style=\"text-align: center\">居中标题</h2>\n# 下个标题\n";
        let first = create(source, 0).unwrap();
        assert_eq!(first.block_text, "居中标题");
        assert_eq!(create(source, 1).unwrap().block_text, "下个标题");
        assert!(create(source, 2).is_none());
    }

    #[test]
    fn migration_removes_only_owned_marker_lines_and_preserves_all_other_bytes() {
        let source = format!(
            "---\r\ntitle: 笔记\r\n---\r\n{}\r\n## 彩色😀\r\n\r\n{}\r\n# 未识别\r\n<!-- mochi:block malformed -->\r\n正文\r\n",
            marker(ID), marker(ID_TWO)
        );
        let legacy = BTreeMap::from([(ID.into(), 0xffabc123)]);
        let migration = migrate(&source, &legacy).unwrap().unwrap();
        assert_eq!(
            migration.source,
            source.replacen(&format!("{}\r\n", marker(ID)), "", 1)
        );
        assert_eq!(migration.colors.len(), 1);
        assert_eq!(migration.colors[0].color, 0xffabc123);
        let matches = resolved(&migration.source, &migration.colors);
        assert_eq!(matches.len(), 1);
        assert!(migration.source[matches[0].start..].starts_with("## 彩色😀"));
    }

    #[test]
    fn migration_preserves_code_frontmatter_references_duplicates_and_separated_markers() {
        let legacy = BTreeMap::from([(ID.into(), 1)]);
        for source in [
            format!("```md\n{}\n# 标题\n```\n", marker(ID)),
            format!("---\n{}\n# 标题\n---\n", marker(ID)),
            format!("{}\n# 标题\n\n[[{ID}]]\n", marker(ID)),
            format!("{}\n# 标题\n{}\n# 另一个\n", marker(ID), marker(ID)),
            format!("{}\n\n# 标题\n", marker(ID)),
            format!("正文 {}\n# 标题\n", marker(ID)),
            format!("{}\n正文\n", marker(ID)),
        ] {
            assert!(migrate(&source, &legacy).unwrap().is_none(), "{source}");
        }
    }
}

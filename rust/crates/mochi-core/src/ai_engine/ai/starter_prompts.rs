//! 空白 AI 对话的随机预设问题与离线预设回答。
//!
//! 不区分场景或阶段，每次打开空白对话直接从题库中随机抽取；
//! 未配置 AI 提供商时点击可直接返回本地内置说明，配置后可交由 Agent 实时解答与执行。

use std::collections::HashSet;
use std::sync::LazyLock;

use rand_core::{OsRng, RngCore};
use serde::Deserialize;

const RAW: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/starter-prompts.json"
));

/// 空白对话默认展示的随机问题数量。
pub const DEFAULT_COUNT: usize = 4;

const PRESET_FOLLOW_UP_PREFIX: &str = "preset:";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StarterPrompt {
    pub id: String,
    pub question_zh: String,
    pub question_en: String,
    pub answer_zh: String,
    pub answer_en: String,
}

impl StarterPrompt {
    pub fn question(&self) -> &str {
        if mochi_i18n::locale() == "en" {
            &self.question_en
        } else {
            &self.question_zh
        }
    }

    pub fn answer(&self) -> &str {
        if mochi_i18n::locale() == "en" {
            &self.answer_en
        } else {
            &self.answer_zh
        }
    }
}

static PROMPTS: LazyLock<Vec<StarterPrompt>> = LazyLock::new(|| {
    serde_json::from_str(RAW).expect("预设问题 JSON 损坏——assets/starter-prompts.json 需修复")
});

/// 全部内置预设问题。
pub fn all() -> &'static [StarterPrompt] {
    &PROMPTS
}

/// 按稳定 ID 查找预设问题。
pub fn find(id: &str) -> Option<&'static StarterPrompt> {
    PROMPTS.iter().find(|item| item.id == id)
}

/// 构造挂在离线预设回复上的追问 ID（用于区分普通模型追问与内置预设追问）。
pub fn preset_follow_up_id(id: &str) -> String {
    format!("{PRESET_FOLLOW_UP_PREFIX}{id}")
}

/// 解析离线预设追问 ID，返回原始预设问题 ID。
pub fn parse_preset_follow_up_id(id: &str) -> Option<&str> {
    id.strip_prefix(PRESET_FOLLOW_UP_PREFIX)
        .filter(|raw| !raw.is_empty())
}

/// 直接随机抽取指定数量的不重复预设问题 ID；池子足够大时尽量避开 `exclude_ids`。
pub fn sample_random_ids(count: usize, exclude_ids: &[String]) -> Vec<String> {
    let seed = OsRng.next_u64();
    let exclude: Vec<&str> = exclude_ids.iter().map(String::as_str).collect();
    sample_with_seed(seed, count, &exclude)
        .into_iter()
        .map(|item| item.id.clone())
        .collect()
}

/// 使用显式种子做无偏 Fisher-Yates 随机抽样（便于测试与复现）。
pub fn sample_with_seed(
    seed: u64,
    count: usize,
    exclude_ids: &[&str],
) -> Vec<&'static StarterPrompt> {
    let total = PROMPTS.len();
    if count == 0 || total == 0 {
        return Vec::new();
    }
    let target = count.min(total);
    let excluded: HashSet<&str> = exclude_ids.iter().copied().collect();

    let mut primary: Vec<&'static StarterPrompt> = PROMPTS
        .iter()
        .filter(|item| !excluded.contains(item.id.as_str()))
        .collect();
    let mut fallback: Vec<&'static StarterPrompt> = PROMPTS
        .iter()
        .filter(|item| excluded.contains(item.id.as_str()))
        .collect();

    let mut state = splitmix64_init(seed);
    shuffle(&mut primary, &mut state);
    shuffle(&mut fallback, &mut state);

    primary.into_iter().chain(fallback).take(target).collect()
}

fn splitmix64_init(seed: u64) -> u64 {
    if seed == 0 {
        0x9e37_79b9_7f4a_7c15
    } else {
        seed
    }
}

fn next_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn shuffle<T>(items: &mut [T], state: &mut u64) {
    for i in (1..items.len()).rev() {
        let j = (next_u64(state) as usize) % (i + 1);
        items.swap(i, j);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_rich_valid_and_unique() {
        let items = all();
        assert!(items.len() >= 40, "预设问题库应足够丰富: {}", items.len());
        let mut seen_ids = HashSet::new();
        let mut seen_zh = HashSet::new();
        let mut seen_en = HashSet::new();
        for item in items {
            assert!(!item.id.trim().is_empty());
            assert!(seen_ids.insert(item.id.as_str()), "重复 id: {}", item.id);
            assert!(
                !item.question_zh.trim().is_empty() && !item.question_en.trim().is_empty(),
                "缺问题文本: {}",
                item.id
            );
            assert!(
                item.answer_zh.trim().len() >= 40 && item.answer_en.trim().len() >= 40,
                "离线预设回答太短: {}",
                item.id
            );
            assert!(
                seen_zh.insert(item.question_zh.as_str()),
                "中文问题重复: {}",
                item.question_zh
            );
            assert!(
                seen_en.insert(item.question_en.as_str()),
                "英文问题重复: {}",
                item.question_en
            );
            assert!(find(&item.id).is_some());
        }
    }

    #[test]
    fn sampling_is_unique_respects_exclusions_and_varies_across_seeds() {
        let first = sample_with_seed(11, DEFAULT_COUNT, &[]);
        assert_eq!(first.len(), DEFAULT_COUNT);
        let first_ids: Vec<&str> = first.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            first_ids.iter().collect::<HashSet<_>>().len(),
            DEFAULT_COUNT
        );

        let second = sample_with_seed(11, DEFAULT_COUNT, &first_ids);
        assert_eq!(second.len(), DEFAULT_COUNT);
        for item in &second {
            assert!(
                !first_ids.contains(&item.id.as_str()),
                "池子充足时不应重复刚展示过的项: {}",
                item.id
            );
        }

        let third = sample_with_seed(999_983, DEFAULT_COUNT, &[]);
        let third_ids: Vec<&str> = third.iter().map(|p| p.id.as_str()).collect();
        assert_ne!(first_ids, third_ids, "不同随机种子应抽出不同组合");
    }

    #[test]
    fn preset_follow_up_id_round_trips() {
        let encoded = preset_follow_up_id("doc-three-lens");
        assert_eq!(parse_preset_follow_up_id(&encoded), Some("doc-three-lens"));
        assert_eq!(parse_preset_follow_up_id("fu-0"), None);
        assert_eq!(parse_preset_follow_up_id("preset:"), None);
    }
}

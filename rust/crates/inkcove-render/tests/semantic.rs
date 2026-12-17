//! 契约 §8.2 语义断言：对 18 份 `.mc` 模板 + 6 份 `.md` 模板 + 使用手册 + 用户指南，
//! 断言解析结果的块序列与数量与冻结基线一致。不依赖像素，也不依赖渲染后端。
//!
//! golden 来源：`cargo run -p inkcove-render --example statsdump -- <assets 目录>` 的输出，
//! 首次生成后人工核对过以下独立可验证项（见 `manifest_checks` 测试）：
//! - 语料共 26 份（24 个模板 + 手册 + 用户指南）；
//! - 使用手册：19 张插图、12 张表格、表格源行 84 + 分隔行 12 = 96 行（契约 §2.6 的「96 行表格」）；
//! - 手册标题层级：H1=1、H2=25、H3=65。
//!
//! 冻结前允许重生成；冻结后任何差异都视为解析层回归。

use inkcove_render::semantic::{stats_of, DocStats};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct Golden {
    files: BTreeMap<String, DocStats>,
}

fn assets_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../mochi-core/assets")
        .canonicalize()
        .expect("mochi-core/assets 不存在")
}

fn golden() -> Golden {
    let raw: Golden =
        serde_json::from_str(include_str!("fixtures/semantic_golden.json"))
            .expect("semantic_golden.json 解析失败");
    // golden 里记录的是生成时的命令行相对路径（`crates/mochi-core/assets/...`）；
    // 统一归一化成相对 `assets/` 的键，测试用 CARGO_MANIFEST_DIR 定位语料。
    Golden {
        files: raw
            .files
            .into_iter()
            .map(|(key, value)| {
                let key = key
                    .trim_start_matches("crates/mochi-core/assets/")
                    .to_owned();
                (key, value)
            })
            .collect(),
    }
}

fn corpus() -> Vec<PathBuf> {
    let root = assets_root();
    let mut files = Vec::new();
    let mut walk = |dir: &Path| {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap_or_else(|error| panic!("读取 {} 失败：{error}", dir.display()))
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_file()
                && matches!(
                    path.extension().and_then(|ext| ext.to_str()),
                    Some("mc" | "md")
                )
            {
                files.push(path);
            }
        }
    };
    walk(&root.join("templates"));
    walk(&root.join("first-workspace-manual"));
    files.push(root.join("Inkcove-user-guide.mc"));
    files
}

fn relative(path: &Path) -> String {
    let root = assets_root();
    path.strip_prefix(&root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

#[test]
fn block_sequence_and_counts_match_frozen_golden() {
    let golden = golden();
    let files = corpus();
    assert_eq!(
        files.len(),
        golden.files.len(),
        "语料数量变化（模板集应为 24 + 手册 + 用户指南）"
    );
    let mut checked = 0usize;
    for path in &files {
        let key = relative(path);
        let expected = golden
            .files
            .get(&key)
            .unwrap_or_else(|| panic!("golden 缺少语料 {key}（新增语料需要重新冻结基线）"));
        let source = std::fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("读取 {} 失败：{error}", path.display()));
        let actual = stats_of(&source);
        assert_eq!(
            &actual, expected,
            "语义统计与冻结基线不一致：{key}"
        );
        checked += 1;
    }
    assert_eq!(checked, 26, "应有 24 个模板 + 手册 + 用户指南");
}

/// 不使用 golden 的独立人工核对项（来自契约 §2.6 的实测数字）。
#[test]
fn manual_has_19_images_12_tables_and_96_table_source_lines() {
    let manual = assets_root().join("first-workspace-manual/Inkcove-使用手册.mc");
    let source = std::fs::read_to_string(&manual).expect("读取使用手册失败");
    let stats = stats_of(&source);
    assert_eq!(stats.images, 19, "手册有 19 张 PNG 插图");
    assert_eq!(stats.tables, 12, "手册有 12 张表格");
    // 每张表源文件里还有一行 `|---|` 分隔行；“96 行是表格”= 84 数据/表头行 + 12 分隔行。
    assert_eq!(
        stats.table_rows + stats.tables,
        96,
        "手册表格源行应为 96 行（{} 行内容 + {} 行分隔）",
        stats.table_rows,
        stats.tables
    );
    assert_eq!(stats.headings, [1, 25, 65, 0, 0, 0], "手册标题层级计数");
}

/// 18 个 `.mc` 模板与 6 个 `.md` 模板都在 golden 里，且模板集确实覆盖 mochi 扩展语法。
#[test]
fn templates_cover_mochi_extensions() {
    let golden = golden();
    let templates: Vec<_> = golden
        .files
        .keys()
        .filter(|key| key.starts_with("templates/"))
        .collect();
    let mc = templates.iter().filter(|key| key.ends_with(".mc")).count();
    let md = templates.iter().filter(|key| key.ends_with(".md")).count();
    assert_eq!(mc, 18, "模板集应有 18 个 .mc");
    assert_eq!(md, 6, "模板集应有 6 个 .md");

    let code_blocks: usize = golden
        .files
        .iter()
        .filter(|(key, _)| key.starts_with("templates/"))
        .map(|(_, stats)| stats.code_blocks)
        .sum();
    assert!(code_blocks >= 6, "模板集应覆盖多个代码块（实测 {code_blocks}）");
    let tables: usize = golden
        .files
        .iter()
        .filter(|(key, _)| key.starts_with("templates/"))
        .map(|(_, stats)| stats.tables)
        .sum();
    assert!(tables >= 20, "模板集应覆盖表格（实测 {tables} 张）");
}

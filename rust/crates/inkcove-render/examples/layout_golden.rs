//! 生成/校对 `tests/fixtures/layout_golden.json`（契约 §8.3）。
//!
//! ```bash
//! # 重新冻结（字体链变化后必须重新跑并在 05-里程碑与验收.md 记录）
//! cargo run -p inkcove-render --example layout_golden > tests/fixtures/layout_golden.json
//! # 只打印当前快照（人读）
//! cargo run -p inkcove-render --example layout_golden
//! ```
//!
//! 冻结集是**代表性 5 份**：使用手册（最长、含表格/图片/容器）、用户指南（中等）、
//! api-reference.mc（表格+代码）、code-notes.mc（代码+公式）、content-outline.mc（多级标题）。

use inkcove_render::render::{layout_snapshot_file, RenderOptions};
use inkcove_render::snapshot::LayoutGolden;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn assets_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../mochi-core/assets")
        .canonicalize()
        .expect("mochi-core/assets 不存在")
}

fn corpus() -> Vec<&'static str> {
    vec![
        "first-workspace-manual/Inkcove-使用手册.mc",
        "Inkcove-user-guide.mc",
        "templates/api-reference.mc",
        "templates/code-notes.mc",
        "templates/content-outline.mc",
    ]
}

fn main() {
    let options = RenderOptions {
        width: 760.0,
        dpi: 2.0,
        ..Default::default()
    };
    let root = assets_root();
    let mut files = BTreeMap::new();
    for relative in corpus() {
        let path = root.join(relative);
        let snapshot = layout_snapshot_file(&path, options.clone())
            .unwrap_or_else(|error| panic!("{} 快照失败：{error:#}", path.display()));
        eprintln!(
            "冻结 {}: lines={} height={:.2} font={:?}",
            relative,
            snapshot.line_count,
            snapshot.height,
            snapshot.font_chain.first()
        );
        files.insert(relative.to_owned(), snapshot);
    }
    let golden = LayoutGolden {
        width: options.width,
        dpi: options.dpi,
        files,
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&golden).expect("序列化 golden 失败")
    );
}

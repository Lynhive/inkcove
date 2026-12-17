//! 全语料端到端渲染巡检（M2/M3 的补充机检，不属于契约 §8 的四类测试）。
//!
//! 覆盖 `mochi-core/assets/` 下全部 26 份语料（24 个模板 + 使用手册 + 用户指南），
//! 每份都走完整贯通线（解析 → 排版 → DrawList → Skia → PNG），断言：
//! 退出无错、PNG 宽 == round(width×dpi)、高 > 0、> 1 KB、块数 > 0。
//!
//! ```bash
//! cargo run -p inkcove-render --example corpus_sweep            # dpi=1，760 逻辑宽
//! cargo run -p inkcove-render --example corpus_sweep -- 2       # dpi=2（慢，全部整页）
//! ```
//!
//! 输出目录默认 `/tmp/corpus-sweep`（可用 `INKCOVE_SWEEP_OUT` 覆盖）。

use inkcove_render::render::{render_file, RenderOptions};
use std::path::{Path, PathBuf};

fn assets_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../mochi-core/assets")
        .canonicalize()
        .expect("mochi-core/assets 不存在")
}

fn corpus() -> Vec<PathBuf> {
    let root = assets_root();
    let mut files = Vec::new();
    let mut walk = |dir: &Path| {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap_or_else(|error| panic!("读取 {} 失败：{error}", dir.display()))
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_file()
                    && matches!(
                        path.extension().and_then(|ext| ext.to_str()),
                        Some("mc" | "md")
                    )
            })
            .collect();
        entries.sort();
        files.extend(entries);
    };
    walk(&root.join("templates"));
    walk(&root.join("first-workspace-manual"));
    files.push(root.join("Inkcove-user-guide.mc"));
    files
}

fn png_size(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "输出不是 PNG");
    (
        u32::from_be_bytes(bytes[16..20].try_into().unwrap()),
        u32::from_be_bytes(bytes[20..24].try_into().unwrap()),
    )
}

fn main() {
    let dpi: f32 = std::env::args()
        .nth(1)
        .map(|value| value.parse().expect("dpi 参数不是数字"))
        .unwrap_or(1.0);
    let out_dir = std::env::var("INKCOVE_SWEEP_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/tmp/corpus-sweep"));
    std::fs::create_dir_all(&out_dir).expect("创建输出目录失败");
    let options = RenderOptions {
        width: 760.0,
        dpi,
        ..Default::default()
    };
    let expected_width = (options.width * dpi).round() as u32;
    let root = assets_root();
    let files = corpus();
    println!(
        "SWEEP start files={} width={} dpi={} expected_px_width={} out={}",
        files.len(),
        options.width,
        dpi,
        expected_width,
        out_dir.display()
    );
    let mut failures = 0usize;
    let mut total_bytes = 0usize;
    for (index, path) in files.iter().enumerate() {
        let relative = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned();
        let started = std::time::Instant::now();
        let result = render_file(path, options.clone());
        match result {
            Ok(output) => {
                let (width, height) = png_size(&output.png);
                let mut problems = Vec::new();
                if width != expected_width {
                    problems.push(format!("宽 {width} != {expected_width}"));
                }
                if height == 0 {
                    problems.push("高为 0".to_owned());
                }
                if output.png.len() <= 1024 {
                    problems.push(format!("PNG 只有 {} B", output.png.len()));
                }
                if output.stats.block_count() == 0 {
                    problems.push("块数为 0".to_owned());
                }
                if problems.is_empty() {
                    total_bytes += output.png.len();
                    let file_name = format!("{:02}-{}", index + 1, relative.replace('/', "__"));
                    let png_path = out_dir.join(format!("{file_name}.png"));
                    let _ = std::fs::write(&png_path, &output.png);
                    println!(
                        "SWEEP ok {} blocks={} png={}x{} bytes={} ms={}",
                        relative,
                        output.stats.block_count(),
                        width,
                        height,
                        output.png.len(),
                        started.elapsed().as_millis()
                    );
                } else {
                    failures += 1;
                    println!("SWEEP FAIL {} :: {}", relative, problems.join("; "));
                }
            }
            Err(error) => {
                failures += 1;
                println!("SWEEP FAIL {relative} :: {error:#}");
            }
        }
    }
    println!(
        "SWEEP done files={} failures={} total_png_bytes={}",
        files.len(),
        failures,
        total_bytes
    );
    if failures > 0 {
        std::process::exit(1);
    }
}

//! 把 `.mc`/`.md` 语料的语义统计（块序列与数量）导出成 JSON。
//!
//! 用法（在 `inkcove-relinux/rust` 下）：
//! ```bash
//! cargo run -p inkcove-render --example statsdump -- <文件或目录>...
//! ```
//! 目录会递归展开 `.mc`/`.md`。输出 `{ "files": { "<相对路径>": DocStats } }`。

use inkcove_render::semantic::{stats_of, DocStats};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn collect(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(path)
            .map(|read| read.filter_map(Result::ok).map(|entry| entry.path()).collect())
            .unwrap_or_default();
        entries.sort();
        for entry in entries {
            collect(&entry, out);
        }
    } else if matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("mc" | "md")
    ) {
        out.push(path.to_path_buf());
    }
}

fn main() {
    let mut paths = Vec::new();
    for arg in std::env::args().skip(1) {
        collect(Path::new(&arg), &mut paths);
    }
    if paths.is_empty() {
        eprintln!("statsdump: 没有找到 .mc/.md 输入");
        std::process::exit(2);
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    let mut files: BTreeMap<String, DocStats> = BTreeMap::new();
    for path in &paths {
        let source = std::fs::read_to_string(path).unwrap_or_default();
        let display = path
            .strip_prefix(&cwd)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned();
        files.insert(display, stats_of(&source));
    }
    let json = serde_json::to_string_pretty(&serde_json::json!({ "files": files }))
        .expect("序列化统计失败");
    println!("{json}");
}

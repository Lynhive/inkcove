//! `inkcove-render` headless CLI（契约 §5.2 / §8.1）。
//!
//! 用法：
//! ```text
//! inkcove-render render   <input.md|input.mc> --out <out.png> [--width 760] [--dpi 2] [--dark] [--max-height N]
//! inkcove-render stats    <input.md|input.mc>            # 只解析并打印语义统计（JSON）
//! inkcove-render snapshot <input.md|input.mc> [--width 760] [--dpi 2]  # Layout 几何快照（JSON）
//! ```
//!
//! 约定：退出码 0 = 成功；非 0 = 失败并在 stderr 打印原因。

use inkcove_render::render::{layout_snapshot_file, render_file, RenderOptions};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "用法:
  inkcove-render render   <input> --out <out.png> [--width 760] [--dpi 2] [--dark] [--max-height N]
  inkcove-render stats    <input>
  inkcove-render snapshot <input> [--width 760] [--dpi 2]";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("inkcove-render: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let Some(command) = args.next() else {
        return Err(format!("缺少子命令\n{USAGE}"));
    };
    let mut positional: Vec<String> = Vec::new();
    let mut out: Option<PathBuf> = None;
    let mut options = RenderOptions::default();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => {
                let value = args.next().ok_or("--out 缺少路径")?;
                out = Some(PathBuf::from(value));
            }
            "--width" => {
                let value = args.next().ok_or("--width 缺少数值")?;
                options.width = value
                    .parse()
                    .map_err(|_| format!("--width 不是数字：{value}"))?;
            }
            "--dpi" => {
                let value = args.next().ok_or("--dpi 缺少数值")?;
                options.dpi = value
                    .parse()
                    .map_err(|_| format!("--dpi 不是数字：{value}"))?;
            }
            "--max-height" => {
                let value = args.next().ok_or("--max-height 缺少数值")?;
                options.max_height = value
                    .parse()
                    .map_err(|_| format!("--max-height 不是数字：{value}"))?;
            }
            "--dark" => options.dark = true,
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(());
            }
            flag if flag.starts_with("--") => return Err(format!("未知选项 {flag}\n{USAGE}")),
            value => positional.push(value.to_owned()),
        }
    }

    if positional.len() != 1 {
        return Err(format!("需要且只需要一个输入文件\n{USAGE}"));
    }
    let input = PathBuf::from(&positional[0]);
    match command.as_str() {
        "render" => {
            let out = out.ok_or("render 需要 --out")?;
            let started = std::time::Instant::now();
            let output = render_file(&input, options).map_err(|error| format!("{error:#}"))?;
            if let Some(parent) = out.parent().filter(|parent| !parent.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("创建输出目录 {} 失败：{error}", parent.display()))?;
            }
            std::fs::write(&out, &output.png)
                .map_err(|error| format!("写出 {} 失败：{error}", out.display()))?;
            println!(
                "RENDERED path={} width_px={} height_px={} layout_height={:.2} blocks={} bytes={} ms={} font_sans={}",
                out.display(),
                output.width_px,
                output.height_px,
                output.layout_height,
                output.stats.block_count(),
                output.png.len(),
                started.elapsed().as_millis(),
                output.font_chain.first().map(String::as_str).unwrap_or("-")
            );
            Ok(())
        }
        "stats" => {
            let source = std::fs::read_to_string(&input)
                .map_err(|error| format!("读取 {} 失败：{error}", input.display()))?;
            let stats = inkcove_render::semantic::stats_of(&source);
            let json = serde_json::to_string_pretty(&stats).map_err(|error| error.to_string())?;
            println!("{json}");
            Ok(())
        }
        "snapshot" => {
            let started = std::time::Instant::now();
            let snapshot = layout_snapshot_file(&input, options)
                .map_err(|error| format!("{error:#}"))?;
            let json = serde_json::to_string_pretty(&snapshot).map_err(|error| error.to_string())?;
            println!("{json}");
            eprintln!(
                "SNAPSHOT lines={} height={:.2} ms={}",
                snapshot.line_count,
                snapshot.height,
                started.elapsed().as_millis()
            );
            Ok(())
        }
        other => Err(format!("未知子命令 {other}\n{USAGE}")),
    }
}

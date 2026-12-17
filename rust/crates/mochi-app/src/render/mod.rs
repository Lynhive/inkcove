//! 阶段 1 的 Skia CPU 光栅后端（从 `inkcove-render` 搬入的单一代码根）。
//!
//! 分层：`fonts`（rustybuzz 成形 + fontdb 字体链）、`skia_cmd`/`skia_replay`（DrawList → Skia
//! 光栅）、`backend`（`measurement::Backend` 的 Skia 实现）、`render`（parse → layout → paint →
//! replay 的 headless 贯通线）、`semantic`/`snapshot`（统计与几何快照）。
//! 仅 macOS 编译（`lib.rs` 里 `#[cfg(target_os = "macos")] pub mod render;`）；Windows 目标不需要它。

pub mod backend;
pub mod fonts;
pub mod render;
pub mod semantic;
pub mod skia_cmd;
pub mod skia_replay;
pub mod snapshot;

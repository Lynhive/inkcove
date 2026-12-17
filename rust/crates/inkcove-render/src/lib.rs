//! `inkcove-render` 退为 `mochi_app` 的下游：CLI / tests / examples 的库入口。
//!
//! 阶段 1 的 Skia 后端与 `ui`/`view` 已按契约收敛回 `mochi-app` 单一代码根；
//! 这里只做 re-export，保证阶段 1 的 11 个测试与语料工具不改调用即可继续跑。

pub use mochi_app::render::{backend, fonts, render, semantic, skia_cmd, skia_replay, snapshot};
pub use mochi_app::ui;

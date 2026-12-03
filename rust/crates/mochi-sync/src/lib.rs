//! Mochi 云同步引擎：端到端加密、本地优先、增量同步。
//!
//! 本 crate 不含 UI 依赖，可同时嵌入桌面端（Windows、macOS）与移动端（Android）。
//! 架构、协议与安全模型详见仓库内的 `sync-server/docs/DESIGN.md`。

pub mod account;
pub mod chunker;
pub mod crypto;
pub mod engine;
pub mod fs_id;
pub mod keys;
pub mod merge;
pub mod objects;
pub mod paths;
pub mod protocol;
pub mod state;
pub mod trash;

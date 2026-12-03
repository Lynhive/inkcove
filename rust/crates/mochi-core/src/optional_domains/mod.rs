//! 可独立剥离维护的可选扩展领域（日程、伙伴、桌面卡片、自动化、工作流与脚本）。

#[allow(unused_imports)]
pub(super) use crate::*;

pub mod agenda;
pub mod base_automation;
pub mod desktop_cards;
pub mod peers;
pub mod script;
pub mod script_security;
pub mod workflows;

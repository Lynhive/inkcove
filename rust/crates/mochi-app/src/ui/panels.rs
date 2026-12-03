//! 面板数据由 App 注入，不直接访问磁盘。

use crate::ui::interaction::HitList;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone};
use mochi_core::ai::agent_inbox::InboxEntry;
use mochi_core::ai::document_mounts::{AiDocumentMount, MountScope};
use mochi_core::sidecars::DocumentComment;

use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::text::{self, Emphasis};
use super::theme::{self, Palette};
use super::widgets::{FieldLook, TextField};

fn basename(path: Option<&Path>) -> String {
    path.and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| mochi_i18n::text("ui.panels.document_unselected").to_owned())
}

/// `toLocaleString('zh-CN', {month, day, hour, minute})` → `09/02 14:05`。
pub fn format_time(ms: i64) -> String {
    match Local.timestamp_millis_opt(ms).single() {
        Some(t) => t.format("%m/%d %H:%M").to_string(),
        None => String::new(),
    }
}

fn close_rect(area: Rect) -> Rect {
    Rect::new(
        area.right - 16.0 - 24.0,
        area.top + 12.0,
        area.right - 16.0,
        area.top + 36.0,
    )
}

fn centered_hint(list: &mut DrawList, area: Rect, y: f32, text: &str, p: &Palette) {
    list.text_aligned(
        Rect::new(area.left + 16.0, y, area.right - 16.0, y + 20.0),
        text,
        TextStyle::Label,
        p.muted,
        Align::Center,
    );
}

// =====================================================================
// 版本历史
// =====================================================================

pub mod version;

// =====================================================================
// 番茄钟
// =====================================================================

pub mod pomodoro;

// =====================================================================
// 评论
// =====================================================================

pub mod comments;

// =====================================================================
// 文档挂载
// =====================================================================

pub mod mounts;

// =====================================================================
// 待批准操作
// =====================================================================

pub mod inbox;

#[cfg(test)]
mod tests;

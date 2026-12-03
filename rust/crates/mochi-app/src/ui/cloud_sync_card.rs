//! 《墨池应急恢复密钥卡》文本格式化与离屏画布绘制。

use super::wrap;
use crate::ui::draw::{DrawList, TextStyle};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::theme::{self, Palette};

pub const RECOVERY_CARD_WIDTH: u32 = 760;
pub const RECOVERY_CARD_HEIGHT: u32 = 520;

pub struct RecoveryCardMeta<'a> {
    pub workspace: &'a str,
    pub server_url: &'a str,
    pub device_name: &'a str,
    pub created_at: &'a str,
}

/// 生成《墨池应急恢复密钥卡.txt》的 UTF-8 文本内容（同时含编号清单与单行粘贴串）。
pub fn format_recovery_card_text(words: &str, meta: &RecoveryCardMeta<'_>) -> String {
    let mut out = String::new();
    out.push_str("============================================================\n");
    out.push_str(mochi_i18n::text("cloud_sync.recovery.card_title"));
    out.push_str("\n============================================================\n");
    if !meta.workspace.is_empty() {
        out.push_str(&mochi_i18n::message(
            "cloud_sync.recovery.card_workspace",
            &[("workspace", meta.workspace.to_owned())],
        ));
        out.push('\n');
    }
    if !meta.server_url.is_empty() {
        out.push_str(&mochi_i18n::message(
            "cloud_sync.recovery.card_server",
            &[("server", meta.server_url.to_owned())],
        ));
        out.push('\n');
    }
    if !meta.device_name.is_empty() {
        out.push_str(&mochi_i18n::message(
            "cloud_sync.recovery.card_device",
            &[("device", meta.device_name.to_owned())],
        ));
        out.push('\n');
    }
    if !meta.created_at.is_empty() {
        out.push_str(&mochi_i18n::message(
            "cloud_sync.recovery.card_created",
            &[("time", meta.created_at.to_owned())],
        ));
        out.push('\n');
    }
    out.push('\n');
    out.push_str(mochi_i18n::text("cloud_sync.recovery.warning"));
    out.push_str("\n\n------------------------------------------------------------\n");
    let list: Vec<&str> = words.split_whitespace().collect();
    for (idx, word) in list.iter().enumerate() {
        out.push_str(&format!("{:>2}. {:<14}", idx + 1, word));
        if (idx + 1) % 4 == 0 || idx + 1 == list.len() {
            out.push('\n');
        }
    }
    out.push_str("------------------------------------------------------------\n");
    out.push_str(&list.join(" "));
    out.push('\n');
    out
}

/// 将《墨池应急恢复密钥卡》绘制到固定画布（`RECOVERY_CARD_WIDTH × RECOVERY_CARD_HEIGHT`），供导出高清 PNG。
pub fn paint_recovery_card(
    list: &mut DrawList,
    words: &str,
    meta: &RecoveryCardMeta<'_>,
    p: &Palette,
) {
    let w = RECOVERY_CARD_WIDTH as f32;
    let h = RECOVERY_CARD_HEIGHT as f32;
    list.rect(Rect::new(0.0, 0.0, w, h), p.background);

    let outer = Rect::new(20.0, 20.0, w - 20.0, h - 20.0);
    list.rounded_rect(outer, theme::RADIUS_DIALOG, p.surface);
    list.rounded_border(outer, theme::RADIUS_DIALOG, p.border);

    let left = outer.left + 28.0;
    let right = outer.right - 28.0;
    let mut y = outer.top + 24.0;

    list.icon_centered(
        Rect::new(left, y, left + 26.0, y + 26.0),
        Icon::SHIELD,
        20.0,
        p.accent,
    );
    list.text(
        Rect::new(left + 34.0, y, right, y + 28.0),
        mochi_i18n::text("cloud_sync.recovery.card_title"),
        TextStyle::Title,
        p.foreground,
    );
    y += 34.0;

    let mut meta_parts = Vec::new();
    if !meta.workspace.is_empty() {
        meta_parts.push(mochi_i18n::message(
            "cloud_sync.recovery.card_workspace",
            &[("workspace", meta.workspace.to_owned())],
        ));
    }
    if !meta.server_url.is_empty() {
        meta_parts.push(mochi_i18n::message(
            "cloud_sync.recovery.card_server",
            &[("server", meta.server_url.to_owned())],
        ));
    }
    if !meta.device_name.is_empty() {
        meta_parts.push(mochi_i18n::message(
            "cloud_sync.recovery.card_device",
            &[("device", meta.device_name.to_owned())],
        ));
    }
    if !meta.created_at.is_empty() {
        meta_parts.push(mochi_i18n::message(
            "cloud_sync.recovery.card_created",
            &[("time", meta.created_at.to_owned())],
        ));
    }
    if !meta_parts.is_empty() {
        let meta_line = meta_parts.join("   ·   ");
        for row in wrap(&meta_line, TextStyle::Caption, right - left) {
            list.text(
                Rect::new(left, y, right, y + 20.0),
                row,
                TextStyle::Caption,
                p.muted,
            );
            y += 20.0;
        }
    }
    y += 8.0;
    list.hline(left, right, y, p.border);
    y += 14.0;

    let warn_lines = wrap(
        mochi_i18n::text("cloud_sync.recovery.warning"),
        TextStyle::Caption,
        right - left - 28.0,
    );
    let warn_h = (warn_lines.len() as f32 * 20.0 + 16.0).max(40.0);
    let warn_rect = Rect::new(left, y, right, y + warn_h);
    list.rounded_rect(warn_rect, theme::RADIUS_CONTROL, p.surface_muted);
    list.rounded_border(warn_rect, theme::RADIUS_CONTROL, p.border);
    let mut wy = warn_rect.top + 8.0;
    for row in warn_lines {
        list.text(
            Rect::new(left + 14.0, wy, right - 14.0, wy + 20.0),
            row,
            TextStyle::Caption,
            p.foreground,
        );
        wy += 20.0;
    }
    y = warn_rect.bottom + 16.0;

    let word_list: Vec<&str> = words.split_whitespace().collect();
    let columns = 4usize;
    let rows = word_list.len().div_ceil(columns).max(1);
    let gap = 10.0;
    let cell_w = (right - left - gap * (columns as f32 - 1.0)) / columns as f32;
    let cell_h = 34.0;
    for (index, word) in word_list.iter().enumerate() {
        let col = index / rows;
        let row = index % rows;
        let cx = left + col as f32 * (cell_w + gap);
        let cy = y + row as f32 * (cell_h + 8.0);
        let cell = Rect::new(cx, cy, cx + cell_w, cy + cell_h);
        list.rounded_rect(cell, theme::RADIUS_SMALL, p.surface_elevated);
        list.rounded_border(cell, theme::RADIUS_SMALL, p.border);
        list.text(
            Rect::new(
                cell.left + 10.0,
                cell.top + 6.0,
                cell.left + 36.0,
                cell.bottom,
            ),
            format!("{}.", index + 1),
            TextStyle::Caption,
            p.muted,
        );
        list.text(
            Rect::new(
                cell.left + 38.0,
                cell.top + 6.0,
                cell.right - 8.0,
                cell.bottom,
            ),
            (*word).to_owned(),
            TextStyle::Label,
            p.foreground,
        );
    }
}

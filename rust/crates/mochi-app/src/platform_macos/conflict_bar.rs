//! C-009 #42：文稿冲突条的两个真实处置按钮。
//!
//! 冲突条只占 editor 顶部一条，不弹 modal；点击后分别由
//! `save::resolve_conflict_use_disk` / `save::resolve_conflict_use_local` 落地。

use crate::ui::draw::{DrawList, TextStyle};
use crate::ui::layout::Rect;
use crate::ui::theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictAction {
    /// 放弃本地改动，载入点击时最新的盘上全文。
    UseDisk,
    /// 用当前本地全文覆盖盘上内容。
    UseLocal,
}

#[derive(Debug, Clone, Copy)]
pub struct ConflictBarLayout {
    pub bar: Rect,
    pub use_disk: Rect,
    pub use_local: Rect,
}

/// 上行说明、下行两按钮；editor 窄时把按钮竖着排，避免被右栏挤掉。
pub fn layout(editor: Rect) -> Option<ConflictBarLayout> {
    if editor.width() < 160.0 || editor.height() < 40.0 {
        return None;
    }
    let wide = editor.width() >= 320.0;
    let desired_h: f32 = if wide { 64.0 } else { 98.0 };
    let bar_h = desired_h.min(editor.height());
    let bar = Rect::new(
        editor.left,
        editor.top,
        editor.right,
        editor.top + bar_h,
    );
    let (use_disk, use_local) = if wide {
        let button_w = 128.0_f32.min((editor.width() - 24.0) / 2.0);
        let button_h = 28.0_f32.min((bar_h - 10.0).max(0.0));
        let bottom = bar.bottom - 7.0;
        let top = bottom - button_h;
        let use_local =
            Rect::new(bar.right - 12.0 - button_w, top, bar.right - 12.0, bottom);
        let use_disk = Rect::new(
            use_local.left - 8.0 - button_w,
            top,
            use_local.left - 8.0,
            bottom,
        );
        (use_disk, use_local)
    } else {
        let left = bar.left + 12.0;
        let right = bar.right - 12.0;
        let disk_top = bar.top + 31.0;
        let disk_bottom = disk_top + 26.0;
        let local_top = disk_bottom + 6.0;
        let local_bottom = local_top + 26.0;
        (
            Rect::new(left, disk_top, right, disk_bottom),
            Rect::new(left, local_top, right, local_bottom),
        )
    };
    Some(ConflictBarLayout {
        bar,
        use_disk,
        use_local,
    })
}

impl ConflictBarLayout {
    pub fn hit(&self, x: f32, y: f32) -> Option<ConflictAction> {
        if self.use_disk.contains(x, y) {
            Some(ConflictAction::UseDisk)
        } else if self.use_local.contains(x, y) {
            Some(ConflictAction::UseLocal)
        } else {
            None
        }
    }
}

pub fn paint(
    list: &mut DrawList,
    editor: Rect,
    hover: Option<ConflictAction>,
    error: Option<&str>,
    palette: &Palette,
) -> Option<ConflictBarLayout> {
    let layout = layout(editor)?;
    list.push_clip(layout.bar);
    list.rect(layout.bar, palette.surface_elevated);
    list.hline(
        layout.bar.left,
        layout.bar.right,
        layout.bar.bottom - 0.5,
        palette.border,
    );
    list.text(
        Rect::new(
            layout.bar.left + 14.0,
            layout.bar.top + 8.0,
            layout.bar.right - 14.0,
            layout.bar.top + 26.0,
        ),
        error.unwrap_or_else(|| mochi_i18n::text("app.save_conflict.description")),
        TextStyle::Caption,
        if error.is_some() {
            palette.danger
        } else {
            palette.foreground
        },
    );
    for (rect, action, key) in [
        (
            layout.use_disk,
            ConflictAction::UseDisk,
            "app.save_conflict.use_disk",
        ),
        (
            layout.use_local,
            ConflictAction::UseLocal,
            "app.save_conflict.use_local",
        ),
    ] {
        let hovered = hover == Some(action);
        let background = if hovered {
            palette.surface_muted
        } else {
            palette.button_background(false)
        };
        list.rect(rect, background);
        list.hline(rect.left, rect.right, rect.top, palette.border);
        list.hline(rect.left, rect.right, rect.bottom - 0.5, palette.border);
        list.vline(rect.left, rect.top, rect.bottom, palette.border);
        list.vline(rect.right - 0.5, rect.top, rect.bottom, palette.border);
        let label = mochi_i18n::text(key);
        let width = crate::ui::text::measure(label, TextStyle::Label);
        let tx = rect.left + ((rect.width() - width) * 0.5).max(6.0);
        list.text(
            Rect::new(
                tx,
                rect.top + ((rect.height() - TextStyle::Label.font_size()) * 0.5).max(0.0),
                rect.right - 4.0,
                rect.bottom - 2.0,
            ),
            label,
            TextStyle::Label,
            palette.foreground,
        );
    }
    list.pop_clip();
    Some(layout)
}

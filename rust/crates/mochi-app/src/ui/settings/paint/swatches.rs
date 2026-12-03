use crate::ui::theme::{self, Palette};

pub(super) fn default_color_swatch(key: &str, p: &Palette) -> u32 {
    if let Some(sub) = key.strip_prefix("appearance.light.") {
        return palette_token_color(theme::tokens().palette(false), sub);
    }
    if let Some(sub) = key.strip_prefix("appearance.dark.") {
        return palette_token_color(theme::tokens().palette(true), sub);
    }
    match key {
        "appearance.accentColor" => p.accent,
        "appearance.navigationBackground" => p.area_navigation_default,
        "appearance.sidebarBackground" => p.area_sidebar_default,
        "appearance.mainBackground" => p.area_main_default,
        "appearance.aiPanelBackground" => p.area_assistant_default,
        "sidebar.treeGuideColor"
        | "outline.guideColor"
        | "lists.blockquoteBorderColor"
        | "code.borderColor"
        | "tables.borderColor"
        | "canvas.gridColor" => p.border,
        "typography.textColor"
        | "headings.textColor"
        | "code.foregroundColor"
        | "tables.textColor" => p.foreground,
        "code.backgroundColor" | "tables.headerBackgroundColor" => p.surface_muted,
        "lists.blockquoteTextColor" | "scrollbar.color" | "schedule.mutedColor" => p.muted,
        "lists.markerColor" | "schedule.entryColor" | "schedule.nowColor" => p.accent,
        "assistant.userBubbleColor" => p.accent_subtle(),
        "schedule.warningColor" => p.warning,
        "schedule.dangerColor" => p.danger,
        "schedule.successColor" => 0x16a34a,
        "schedule.taskColor" => 0x3b82f6,
        "schedule.routineColor" => 0x8b5cf6,
        "schedule.wishColor" => 0xec4899,
        "schedule.goalColor" => 0xf59e0b,
        _ => p.muted,
    }
}

fn palette_token_color(pal: &Palette, token: &str) -> u32 {
    match token {
        "background" => pal.background,
        "foreground" => pal.foreground,
        "muted" => pal.muted,
        "surface" => pal.surface,
        "surfaceElevated" => pal.surface_elevated,
        "surfaceMuted" => pal.surface_muted,
        "border" => pal.border,
        "danger" => pal.danger,
        _ => pal.border,
    }
}

//! 文档三视图（文稿 / 导图 / 演示）顶栏与演示模式舞台的 UI 布局及 Direct2D 绘制：
//! 将三视图切换收纳进顶栏右侧「三个点」（`⋯`）菜单，并适配窄窗、分屏及多章节演示舞台。

use super::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Rect,
    text,
    theme::{self, Palette},
    toolbar,
};
use crate::ui::interaction::hit_region;

const MORE_PAD_X: f32 = 12.0;
const MORE_PAD_Y: f32 = 6.0;
const MORE_BUTTON: f32 = 28.0;
const MORE_ICON: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DocLens {
    #[default]
    Manuscript,
    MindMap,
    Presentation,
}

impl DocLens {
    pub const ALL: [Self; 3] = [Self::Manuscript, Self::MindMap, Self::Presentation];

    pub fn label(self) -> &'static str {
        match self {
            Self::Manuscript => mochi_i18n::text("app.doc_lens.manuscript"),
            Self::MindMap => mochi_i18n::text("app.doc_lens.mindmap"),
            Self::Presentation => mochi_i18n::text("app.doc_lens.presentation"),
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Manuscript => Icon::FILE_TEXT,
            Self::MindMap => Icon::NETWORK,
            Self::Presentation => Icon::MONITOR,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PresentationTheme {
    #[default]
    Auto,
    XuanPaper,
    Inkstone,
}

#[derive(Debug, Clone, Copy)]
pub struct ZenDeckColors {
    pub is_inkstone: bool,
    pub stage_bg: u32,
    pub sheet_bg: u32,
    pub sheet_border: u32,
    pub seal_red: u32,
    pub jade_accent: u32,
    pub palette: Palette,
}

pub fn resolve_zen_colors(base: &Palette, pref: PresentationTheme) -> ZenDeckColors {
    let is_inkstone = match pref {
        PresentationTheme::Auto => theme::is_dark(base),
        PresentationTheme::XuanPaper => false,
        PresentationTheme::Inkstone => true,
    };
    if is_inkstone {
        let mut p = *base;
        p.background = 0x15181D;
        p.surface = 0x1C2027;
        p.surface_muted = 0x222730;
        p.foreground = 0xECE8DF;
        p.muted = 0x8C929D;
        p.border = 0x2A303B;
        p.accent = 0x6BA896;
        ZenDeckColors {
            is_inkstone: true,
            stage_bg: 0x0D0F12,
            sheet_bg: 0x15181D,
            sheet_border: 0x282E38,
            seal_red: 0xE04838,
            jade_accent: 0x6BA896,
            palette: p,
        }
    } else {
        let mut p = *base;
        p.background = 0xFAF7F0;
        p.surface = 0xF3EFE5;
        p.surface_muted = 0xECE6D9;
        p.foreground = 0x1F2328;
        p.muted = 0x766F63;
        p.border = 0xDFD7C8;
        p.accent = 0x3B6E5C;
        ZenDeckColors {
            is_inkstone: false,
            stage_bg: 0xECE6DA,
            sheet_bg: 0xFAF7F0,
            sheet_border: 0xDCD3C2,
            seal_red: 0xCE3B2B,
            jade_accent: 0x3B6E5C,
            palette: p,
        }
    }
}

/// 计算顶栏右端与编辑器格式栏 `Hit::More` 完全同位的「三个点」（`⋯`）按钮矩形。
pub fn layout_more_button(bar: Rect, right_reserved: f32) -> Rect {
    if bar.is_empty() {
        return Rect::ZERO;
    }
    let pad_x = MORE_PAD_X.min((bar.width() * 0.5).max(0.0));
    let right = (bar.right - pad_x - right_reserved).max(bar.left);
    let left = (right - MORE_BUTTON).max(bar.left);
    let top = bar.top + MORE_PAD_Y.min((bar.height() * 0.5).max(0.0));
    let bottom = (top + MORE_BUTTON).min(bar.bottom);
    Rect::new(left, top, right, bottom)
}

pub fn paint_more_button(list: &mut DrawList, rect: Rect, hovered: bool, open: bool, p: &Palette) {
    if rect.is_empty() {
        return;
    }
    let sep_x = rect.left - 5.0;
    if sep_x > 4.0 && rect.height() > 14.0 {
        list.rect(
            Rect::new(sep_x, rect.top + 7.0, sep_x + 1.0, rect.bottom - 7.0),
            p.border,
        );
    }
    let color = if open {
        list.rounded_rect(rect, 6.0, p.selection_background_on(p.background));
        p.accent_text()
    } else if hovered {
        list.rounded_rect(rect, 6.0, p.hover_background());
        p.foreground
    } else {
        p.muted
    };
    list.icon_centered(rect, Icon::MORE_HORIZONTAL, MORE_ICON, color);
}

pub fn paint_mindmap_lens_topbar(
    list: &mut DrawList,
    bar: Rect,
    max_right: f32,
    doc_title: &str,
    p: &Palette,
) {
    list.surface(bar, p.background);
    list.hline(bar.left, bar.right, bar.bottom - 1.0, p.border);
    let left_area = Rect::new(
        bar.left + 12.0,
        bar.top,
        (max_right - 10.0).max(bar.left + 12.0),
        bar.bottom,
    );
    if left_area.width() < 24.0 {
        return;
    }
    let title_shown = text::ellipsize(
        doc_title,
        TextStyle::Label,
        240.0_f32.min(left_area.width()),
    );
    let title_w = text::measure(&title_shown, TextStyle::Label);
    list.text(
        Rect::new(
            left_area.left,
            bar.top,
            (left_area.left + title_w + 6.0).min(left_area.right),
            bar.bottom,
        ),
        title_shown,
        TextStyle::Label,
        p.foreground,
    );
    let hint_left = left_area.left + title_w + 18.0;
    if left_area.right - hint_left > 120.0 {
        let hint = text::ellipsize(
            mochi_i18n::text("app.doc_lens.mindmap_hint"),
            TextStyle::Caption,
            left_area.right - hint_left,
        );
        list.text(
            Rect::new(hint_left, bar.top, left_area.right, bar.bottom),
            hint,
            TextStyle::Caption,
            p.muted,
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeckHit {
    PrevSlide,
    NextSlide,
    ToggleSpotlight,
    ToggleLaser,
    ToggleTheme,
    SlideDot(usize),
}

#[derive(Debug, Clone, Default)]
pub struct DeckBarLayout {
    pub prev_btn: Rect,
    pub counter_rect: Rect,
    pub next_btn: Rect,
    pub title_rect: Rect,
    pub spotlight_btn: Rect,
    pub laser_btn: Rect,
    pub theme_btn: Rect,
}

impl DeckBarLayout {
    pub fn hit(&self, x: f32, y: f32) -> Option<DeckHit> {
        if self.prev_btn.contains(x, y) {
            Some(DeckHit::PrevSlide)
        } else if self.next_btn.contains(x, y) {
            Some(DeckHit::NextSlide)
        } else if self.spotlight_btn.contains(x, y) {
            Some(DeckHit::ToggleSpotlight)
        } else if self.laser_btn.contains(x, y) {
            Some(DeckHit::ToggleLaser)
        } else if self.theme_btn.contains(x, y) {
            Some(DeckHit::ToggleTheme)
        } else {
            None
        }
    }
}

pub fn layout_deck_topbar(bar: Rect, max_right: f32, is_inkstone: bool) -> DeckBarLayout {
    let usable_right = (max_right - 8.0).max(bar.left);
    let avail = usable_right - bar.left;
    if bar.is_empty() || avail < 70.0 {
        return DeckBarLayout::default();
    }
    let btn_top = bar.top + ((bar.height() - 27.0) * 0.5).max(4.0);
    let btn_bottom = (btn_top + 27.0).min(bar.bottom - 4.0);

    let prev_btn = Rect::new(bar.left + 12.0, btn_top, bar.left + 38.0, btn_bottom);
    let (counter_rect, next_btn) = if avail >= 146.0 {
        let counter = Rect::new(
            prev_btn.right + 4.0,
            btn_top,
            prev_btn.right + 64.0,
            btn_bottom,
        );
        let next = Rect::new(
            counter.right + 4.0,
            btn_top,
            (counter.right + 30.0).min(usable_right),
            btn_bottom,
        );
        (counter, next)
    } else {
        let next = Rect::new(
            prev_btn.right + 4.0,
            btn_top,
            (prev_btn.right + 30.0).min(usable_right),
            btn_bottom,
        );
        (Rect::ZERO, next)
    };

    let theme_label = if is_inkstone {
        mochi_i18n::text("app.doc_lens.theme_ink")
    } else {
        mochi_i18n::text("app.doc_lens.theme_xuan")
    };
    let theme_w = (text::measure(theme_label, TextStyle::Caption) + 32.0).max(68.0);
    let laser_w = (text::measure(mochi_i18n::text("app.doc_lens.laser"), TextStyle::Caption)
        + 30.0)
        .max(68.0);
    let spot_w = (text::measure(
        mochi_i18n::text("app.doc_lens.spotlight"),
        TextStyle::Caption,
    ) + 32.0)
        .max(68.0);

    let mut right = usable_right;
    let theme_btn = if right - theme_w > next_btn.right + 8.0 {
        let r = Rect::new(right - theme_w, btn_top, right, btn_bottom);
        right = r.left - 6.0;
        r
    } else {
        Rect::ZERO
    };
    let laser_btn = if right - laser_w > next_btn.right + 8.0 {
        let r = Rect::new(right - laser_w, btn_top, right, btn_bottom);
        right = r.left - 6.0;
        r
    } else {
        Rect::ZERO
    };
    let spotlight_btn = if right - spot_w > next_btn.right + 8.0 {
        let r = Rect::new(right - spot_w, btn_top, right, btn_bottom);
        right = r.left - 10.0;
        r
    } else {
        Rect::ZERO
    };

    let title_rect = Rect::new(
        next_btn.right + 12.0,
        bar.top,
        right.max(next_btn.right + 12.0),
        bar.bottom,
    );

    DeckBarLayout {
        prev_btn,
        counter_rect,
        next_btn,
        title_rect,
        spotlight_btn,
        laser_btn,
        theme_btn,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn paint_deck_topbar(
    list: &mut DrawList,
    bar: Rect,
    lay: &DeckBarLayout,
    slide_idx: usize,
    slide_total: usize,
    slide_title: &str,
    spotlight_on: bool,
    laser_on: bool,
    hover: Option<DeckHit>,
    zen: &ZenDeckColors,
) {
    let p = &zen.palette;
    list.surface(bar, zen.sheet_bg);
    list.hline(bar.left, bar.right, bar.bottom - 1.0, zen.sheet_border);

    let can_prev = slide_idx > 0;
    let can_next = slide_idx + 1 < slide_total;
    paint_icon_pill(
        list,
        lay.prev_btn,
        Icon::CHEVRON_LEFT,
        can_prev,
        hover == Some(DeckHit::PrevSlide),
        p,
    );
    if !lay.counter_rect.is_empty() {
        let page_str = format!("{:02} / {:02}", slide_idx + 1, slide_total.max(1));
        list.rounded_rect(
            lay.counter_rect,
            5.5,
            theme::mix(
                zen.seal_red,
                zen.sheet_bg,
                if zen.is_inkstone { 0.16 } else { 0.09 },
            ),
        );
        list.text_aligned(
            lay.counter_rect,
            page_str,
            TextStyle::Caption,
            zen.seal_red,
            Align::Center,
        );
    }
    paint_icon_pill(
        list,
        lay.next_btn,
        Icon::CHEVRON_RIGHT,
        can_next,
        hover == Some(DeckHit::NextSlide),
        p,
    );

    if lay.title_rect.width() > 36.0 {
        let shown = text::ellipsize(slide_title, TextStyle::Label, lay.title_rect.width());
        list.text(lay.title_rect, shown, TextStyle::Label, p.foreground);
    }

    if !lay.spotlight_btn.is_empty() {
        paint_toggle_pill(
            list,
            lay.spotlight_btn,
            Some(Icon::SPARKLES),
            mochi_i18n::text("app.doc_lens.spotlight"),
            spotlight_on,
            zen.jade_accent,
            hover == Some(DeckHit::ToggleSpotlight),
            p,
        );
    }
    if !lay.laser_btn.is_empty() {
        paint_laser_pill(
            list,
            lay.laser_btn,
            mochi_i18n::text("app.doc_lens.laser"),
            laser_on,
            zen.seal_red,
            hover == Some(DeckHit::ToggleLaser),
            p,
        );
    }
    if !lay.theme_btn.is_empty() {
        let (icon, label) = if zen.is_inkstone {
            (Icon::MOON, mochi_i18n::text("app.doc_lens.theme_ink"))
        } else {
            (Icon::SUN, mochi_i18n::text("app.doc_lens.theme_xuan"))
        };
        paint_toggle_pill(
            list,
            lay.theme_btn,
            Some(icon),
            label,
            false,
            zen.jade_accent,
            hover == Some(DeckHit::ToggleTheme),
            p,
        );
    }
}

fn paint_icon_pill(
    list: &mut DrawList,
    rect: Rect,
    icon: Icon,
    enabled: bool,
    hovered: bool,
    p: &Palette,
) {
    if rect.is_empty() {
        return;
    }
    if hovered && enabled {
        list.rounded_rect(rect, 5.5, p.surface_muted);
    }
    list.rounded_border(rect, 5.5, p.border);
    let fg = if !enabled {
        theme::mix(p.muted, p.background, 0.45)
    } else if hovered {
        p.foreground
    } else {
        p.muted
    };
    list.icon_centered(rect, icon, 14.0, fg);
}

#[allow(clippy::too_many_arguments)]
fn paint_toggle_pill(
    list: &mut DrawList,
    rect: Rect,
    icon: Option<Icon>,
    label: &str,
    active: bool,
    accent: u32,
    hovered: bool,
    p: &Palette,
) {
    let dark = theme::is_dark(p);
    let bg = if active {
        theme::mix(accent, p.background, if dark { 0.24 } else { 0.14 })
    } else if hovered {
        p.surface_muted
    } else {
        p.surface
    };
    let border = if active {
        theme::mix(accent, p.border, 0.68)
    } else {
        p.border
    };
    list.rounded_rect(rect, 5.5, bg);
    list.rounded_border(rect, 5.5, border);
    let fg = if active { accent } else { p.foreground };
    if let Some(ic) = icon {
        let icon_r = Rect::new(rect.left + 6.0, rect.top, rect.left + 22.0, rect.bottom);
        list.icon_centered(icon_r, ic, 13.0, fg);
        list.text(
            Rect::new(rect.left + 24.0, rect.top, rect.right - 6.0, rect.bottom),
            label,
            TextStyle::Caption,
            fg,
        );
    } else {
        list.text_aligned(rect, label, TextStyle::Caption, fg, Align::Center);
    }
}

fn paint_laser_pill(
    list: &mut DrawList,
    rect: Rect,
    label: &str,
    active: bool,
    seal_red: u32,
    hovered: bool,
    p: &Palette,
) {
    let dark = theme::is_dark(p);
    let bg = if active {
        theme::mix(seal_red, p.background, if dark { 0.24 } else { 0.12 })
    } else if hovered {
        p.surface_muted
    } else {
        p.surface
    };
    let border = if active {
        theme::mix(seal_red, p.border, 0.72)
    } else {
        p.border
    };
    list.rounded_rect(rect, 5.5, bg);
    list.rounded_border(rect, 5.5, border);
    let cy = (rect.top + rect.bottom) * 0.5;
    let cx = rect.left + 13.0;
    if active {
        list.rounded_rect_alpha(
            Rect::new(cx - 6.0, cy - 6.0, cx + 6.0, cy + 6.0),
            6.0,
            seal_red,
            0.28,
        );
    }
    list.rounded_rect(
        Rect::new(cx - 3.5, cy - 3.5, cx + 3.5, cy + 3.5),
        3.5,
        seal_red,
    );
    let fg = if active { seal_red } else { p.foreground };
    list.text(
        Rect::new(rect.left + 22.0, rect.top, rect.right - 6.0, rect.bottom),
        label,
        TextStyle::Caption,
        fg,
    );
}

#[derive(Debug, Clone, Default)]
pub struct SlideStageLayout {
    pub stage_rect: Rect,
    pub sheet_rect: Rect,
    pub inner_frame: Rect,
    pub content_rect: Rect,
    pub dots: Vec<(usize, Rect)>,
    pub progress_track: Rect,
    pub slide_total: usize,
}

impl SlideStageLayout {
    pub fn hit_dot(&self, x: f32, y: f32) -> Option<usize> {
        if let Some((i, _)) = hit_region(&self.dots, x, y, |(_, r)| {
            Rect::new(r.left - 2.5, r.top - 6.0, r.right + 2.5, r.bottom + 6.0)
        }) {
            return Some(*i);
        }
        if !self.progress_track.is_empty() && self.slide_total > 0 {
            let hit_box = Rect::new(
                self.progress_track.left - 4.0,
                self.progress_track.top - 6.0,
                self.progress_track.right + 4.0,
                self.progress_track.bottom + 6.0,
            );
            if hit_box.contains(x, y) {
                let ratio = ((x - self.progress_track.left) / self.progress_track.width().max(1.0))
                    .clamp(0.0, 0.9999);
                return Some((ratio * self.slide_total as f32) as usize);
            }
        }
        None
    }
}

pub fn layout_slide_stage(area: Rect, slide_count: usize, is_cover: bool) -> SlideStageLayout {
    if area.is_empty() {
        return SlideStageLayout::default();
    }
    let pad_x = (area.width() * 0.045)
        .clamp(8.0, 56.0)
        .min((area.width() * 0.12).max(4.0));
    let pad_top = (area.height() * 0.04)
        .clamp(8.0, 36.0)
        .min((area.height() * 0.10).max(4.0));
    let pad_bottom = (area.height() * 0.065)
        .clamp(18.0, 48.0)
        .min((area.height() * 0.18).max(12.0));
    let avail_w = (area.width() - pad_x * 2.0)
        .max(40.0)
        .min(area.width().max(1.0));
    let avail_h = (area.height() - pad_top - pad_bottom)
        .max(40.0)
        .min((area.height() - pad_top).max(1.0));
    let sheet_w = avail_w.min(1120.0);
    let sheet_left = area.left + (area.width() - sheet_w) * 0.5;
    let sheet_rect = Rect::new(
        sheet_left,
        area.top + pad_top,
        sheet_left + sheet_w,
        (area.top + pad_top + avail_h).min(area.bottom),
    );
    let frame_inset = 10.0_f32.min(sheet_w * 0.03).min(sheet_rect.height() * 0.04);
    let inner_frame = Rect::new(
        sheet_rect.left + frame_inset,
        sheet_rect.top + frame_inset,
        (sheet_rect.right - frame_inset).max(sheet_rect.left + frame_inset),
        (sheet_rect.bottom - frame_inset).max(sheet_rect.top + frame_inset),
    );
    let content_pad_x = (sheet_w * 0.04)
        .clamp(12.0, 44.0)
        .min((sheet_w * 0.15).max(6.0));
    let content_pad_top = if is_cover {
        (sheet_rect.height() * 0.16).clamp(16.0, 96.0)
    } else {
        (sheet_rect.height() * 0.055).clamp(12.0, 40.0)
    }
    .min((sheet_rect.height() * 0.35).max(6.0));
    let content_pad_bottom = 20.0_f32.min((sheet_rect.height() * 0.18).max(6.0));
    let content_rect = Rect::new(
        sheet_rect.left + content_pad_x,
        (sheet_rect.top + content_pad_top).min(sheet_rect.bottom),
        (sheet_rect.right - content_pad_x).max(sheet_rect.left + content_pad_x),
        (sheet_rect.bottom - content_pad_bottom).max(sheet_rect.top + content_pad_top),
    );

    let total = slide_count.max(1);
    let max_dots_w = (sheet_rect.width() - 20.0).max(32.0);
    let footer_h = (area.bottom - sheet_rect.bottom).max(0.0);
    let dots_y = if footer_h >= 10.0 {
        sheet_rect.bottom + (footer_h - 5.0) * 0.5
    } else {
        (area.bottom - 7.0).max(area.top)
    };

    let mut dots = Vec::new();
    let mut progress_track = Rect::ZERO;
    if footer_h >= 8.0 {
        let min_gap = 2.0_f32;
        let max_fit_dot_w = if total == 1 {
            18.0
        } else {
            (max_dots_w - min_gap * (total - 1) as f32) / total as f32
        };
        if total <= 48 && max_fit_dot_w >= 3.5 {
            let gap = if total == 1 {
                0.0
            } else {
                ((max_dots_w * 0.22) / (total - 1) as f32).clamp(2.0, 6.0)
            };
            let dot_w = ((max_dots_w - gap * (total - 1) as f32) / total as f32).clamp(3.5, 18.0);
            let total_dots_w = total as f32 * dot_w + (total - 1) as f32 * gap;
            let mut dx = area.left + (area.width() - total_dots_w) * 0.5;
            for i in 0..total {
                dots.push((i, Rect::from_size(dx, dots_y, dot_w, 5.0)));
                dx += dot_w + gap;
            }
        } else {
            let track_w = max_dots_w.min(280.0);
            let tx = area.left + (area.width() - track_w) * 0.5;
            progress_track = Rect::from_size(tx, dots_y, track_w, 4.5);
        }
    }

    SlideStageLayout {
        stage_rect: area,
        sheet_rect,
        inner_frame,
        content_rect,
        dots,
        progress_track,
        slide_total: total,
    }
}

pub fn paint_slide_backdrop_and_sheet(
    list: &mut DrawList,
    stage: &SlideStageLayout,
    active_slide: usize,
    slide_total: usize,
    zen: &ZenDeckColors,
) {
    if stage.stage_rect.is_empty() {
        return;
    }
    list.surface(stage.stage_rect, zen.stage_bg);

    // 柔和宣纸/端砚投影与装裱内框线
    list.rounded_rect_alpha(
        Rect::new(
            stage.sheet_rect.left + 2.0,
            stage.sheet_rect.top + 6.0,
            stage.sheet_rect.right + 2.0,
            (stage.sheet_rect.bottom + 8.0).min(stage.stage_rect.bottom),
        ),
        10.0,
        0x000000,
        if zen.is_inkstone { 0.34 } else { 0.08 },
    );
    list.rounded_surface(stage.sheet_rect, 10.0, zen.sheet_bg);
    list.rounded_border(stage.sheet_rect, 10.0, zen.sheet_border);

    // 幻灯片内框四角细线角标
    let f = stage.inner_frame;
    if f.width() > 80.0 && f.height() > 80.0 {
        let arm = 14.0_f32;
        let mark_color = theme::mix(
            zen.seal_red,
            zen.sheet_border,
            if zen.is_inkstone { 0.42 } else { 0.36 },
        );
        // 左上角
        list.hline(f.left, f.left + arm, f.top, mark_color);
        list.vline(f.left, f.top, f.top + arm, mark_color);
        // 右上角
        list.hline(f.right - arm, f.right, f.top, mark_color);
        list.vline(f.right, f.top, f.top + arm, mark_color);
        // 左下角
        list.hline(f.left, f.left + arm, f.bottom, mark_color);
        list.vline(f.left, f.bottom - arm, f.bottom, mark_color);
        // 右下角
        list.hline(f.right - arm, f.right, f.bottom, mark_color);
        list.vline(f.right, f.bottom - arm, f.bottom, mark_color);
    }

    let muted_dot = theme::mix(
        zen.palette.muted,
        zen.stage_bg,
        if zen.is_inkstone { 0.38 } else { 0.42 },
    );
    // 底部极简进度竹节条（多章节或极窄分栏时自适应为连续进度轨）
    if !stage.dots.is_empty() {
        let clamped_cur = active_slide.min(stage.dots.len().saturating_sub(1));
        for &(idx, rect) in &stage.dots {
            let color = if idx == clamped_cur {
                zen.seal_red
            } else {
                muted_dot
            };
            list.rounded_rect(rect, 2.5, color);
        }
    } else if !stage.progress_track.is_empty() {
        let track = stage.progress_track;
        list.rounded_rect(track, 2.25, muted_dot);
        let total = slide_total.max(1);
        let cur = active_slide.min(total - 1);
        let thumb_w = (track.width() / total as f32).clamp(10.0, track.width());
        let max_offset = (track.width() - thumb_w).max(0.0);
        let ratio = if total <= 1 {
            0.0
        } else {
            cur as f32 / (total - 1) as f32
        };
        let tx = track.left + max_offset * ratio;
        list.rounded_rect(
            Rect::from_size(tx, track.top, thumb_w, track.height()),
            2.25,
            zen.seal_red,
        );
    }
}

/// 在演示页代码块上绘制「代码行聚光灯」：压暗其余代码行，高亮当前讲解行。
pub fn paint_code_spotlight(
    list: &mut DrawList,
    clip_rect: Rect,
    code_lines: &[(usize, usize, Rect, Rect)],
    target: Option<(usize, usize)>,
    zen: &ZenDeckColors,
) {
    if code_lines.is_empty() || clip_rect.is_empty() {
        return;
    }
    let resolved = target
        .and_then(|(b, l)| {
            code_lines
                .iter()
                .find(|&&(bi, li, _, _)| bi == b && li == l)
                .copied()
        })
        .or_else(|| code_lines.first().copied());
    let Some((target_block, _, body_rect, focus_line_rect)) = resolved else {
        return;
    };

    list.push_clip(clip_rect);
    let veil_color = if zen.is_inkstone { 0x0B0D11 } else { 0x1E2229 };
    let veil_alpha = if zen.is_inkstone { 0.62 } else { 0.42 };

    let focus_top = (focus_line_rect.top - 1.5).max(body_rect.top);
    let focus_bottom = (focus_line_rect.bottom + 1.5).min(body_rect.bottom);

    if focus_top > body_rect.top {
        list.rounded_rect_alpha(
            Rect::new(body_rect.left, body_rect.top, body_rect.right, focus_top),
            2.0,
            veil_color,
            veil_alpha,
        );
    }
    if focus_bottom < body_rect.bottom {
        list.rounded_rect_alpha(
            Rect::new(
                body_rect.left,
                focus_bottom,
                body_rect.right,
                body_rect.bottom,
            ),
            2.0,
            veil_color,
            veil_alpha,
        );
    }

    // 聚光灯焦点行暖玉底衬 + 左侧竹青/朱砂指示竖条
    let highlight_rect = Rect::new(body_rect.left, focus_top, body_rect.right, focus_bottom);
    list.rounded_rect_alpha(
        highlight_rect,
        3.0,
        zen.jade_accent,
        if zen.is_inkstone { 0.14 } else { 0.10 },
    );
    list.rounded_rect(
        Rect::new(
            body_rect.left + 1.0,
            focus_top,
            body_rect.left + 4.5,
            focus_bottom,
        ),
        1.75,
        zen.jade_accent,
    );
    let _ = target_block;
    list.pop_clip();
}

/// 在演示台上方绘制鼠标「朱砂激光笔」发光圆点与渐隐拖尾。
pub fn paint_laser_pointer(
    list: &mut DrawList,
    clip_rect: Rect,
    trail: &[(f32, f32, f32)],
    head: Option<(f32, f32)>,
    seal_red: u32,
) {
    if clip_rect.is_empty() || (trail.is_empty() && head.is_none()) {
        return;
    }
    list.push_clip(clip_rect);
    for window in trail.windows(2) {
        let (x0, y0, _) = window[0];
        let (x1, y1, life) = window[1];
        let steps = (((x1 - x0).hypot(y1 - y0) / 4.0).ceil() as usize).clamp(1, 12);
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let px = x0 + (x1 - x0) * t;
            let py = y0 + (y1 - y0) * t;
            let r = (1.5 + 2.8 * life).clamp(1.2, 4.5);
            list.rounded_rect_alpha(
                Rect::new(px - r, py - r, px + r, py + r),
                r,
                seal_red,
                (0.46 * life).clamp(0.03, 0.52),
            );
        }
    }
    if let Some((hx, hy)) = head {
        if clip_rect.contains(hx, hy) {
            list.rounded_rect_alpha(
                Rect::new(hx - 13.0, hy - 13.0, hx + 13.0, hy + 13.0),
                13.0,
                seal_red,
                0.18,
            );
            list.rounded_rect_alpha(
                Rect::new(hx - 7.5, hy - 7.5, hx + 7.5, hy + 7.5),
                7.5,
                seal_red,
                0.45,
            );
            list.rounded_rect(
                Rect::new(hx - 4.2, hy - 4.2, hx + 4.2, hy + 4.2),
                4.2,
                seal_red,
            );
            list.rounded_rect(
                Rect::new(hx - 2.0, hy - 2.0, hx + 2.0, hy + 2.0),
                2.0,
                0xFFF6F4,
            );
        }
    }
    let _ = toolbar::HEIGHT;
    list.pop_clip();
}

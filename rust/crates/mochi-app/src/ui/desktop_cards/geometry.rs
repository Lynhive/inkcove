//! 计算桌面卡片行、模块和设置项的尺寸与位置。
use super::{
    chrome::CARD_PAD_X,
    model::{ModuleKind, PageExt, ROUTES},
    Hit, State,
};
use crate::ui::interaction::{HitList, ScrollState};
use crate::ui::layout::{Edges, Rect};

pub(super) const ACTION_SIZE: f32 = 32.0;
pub(super) const ACTION_GAP: f32 = 8.0;
pub(super) const SCROLL_END_SPACE: f32 = 32.0;
pub const CARD_ROW_HEIGHT: f32 = 112.0;
pub const MODULE_ROW_HEIGHT: f32 = 76.0;
pub const OPTION_ROW_HEIGHT: f32 = 52.0;
pub(super) const APPEARANCE_PREF_HEADER_H: f32 = 42.0;
pub(super) const APPEARANCE_PREF_ROW_H: f32 = 42.0;

pub(super) fn editor_tab_rect(body: Rect, index: usize, count: usize) -> Rect {
    let gap = 2.0;
    let inner_w = (body.width() - 4.0).max(1.0);
    let width = ((inner_w - (count - 1) as f32 * gap) / count as f32).clamp(1.0, 108.0);
    Rect::from_size(
        body.left + 2.0 + index as f32 * (width + gap),
        body.top + 46.0,
        width,
        26.0,
    )
}

pub(super) fn editor_tabs_bar(body: Rect, count: usize) -> Rect {
    let last = editor_tab_rect(body, count.saturating_sub(1), count);
    Rect::new(
        body.left,
        body.top + 44.0,
        (last.right + 2.0).min(body.right),
        body.top + 74.0,
    )
}

pub(super) fn editor_status_rects(body: Rect, card_index: usize) -> [(Rect, Hit); 2] {
    if body.width() >= 380.0 {
        let btn_w = 78.0;
        let gap = 6.0;
        let vis = Rect::from_size(body.right - btn_w * 2.0 - gap, body.top + 5.0, btn_w, 30.0);
        let lock = Rect::from_size(body.right - btn_w, body.top + 5.0, btn_w, 30.0);
        [
            (vis, Hit::CardVisible(card_index)),
            (lock, Hit::CardLock(card_index)),
        ]
    } else {
        let vis = Rect::from_size(
            (body.right - 68.0).max(body.left),
            body.top + 5.0,
            31.0,
            30.0,
        );
        let lock = Rect::from_size(
            (body.right - 31.0).max(body.left),
            body.top + 5.0,
            31.0,
            30.0,
        );
        [
            (vis, Hit::CardVisible(card_index)),
            (lock, Hit::CardLock(card_index)),
        ]
    }
}

pub(super) fn options_toolbar_rects(options_body: Rect) -> (Rect, Rect, Rect, Option<Rect>) {
    let track_w = 172.0_f32.min(options_body.width().max(4.0));
    let track = Rect::from_size(options_body.left, options_body.top, track_w, 30.0);
    let item_w = ((track.width() - 6.0) * 0.5).max(1.0);
    let tab0 = Rect::from_size(track.left + 2.0, track.top + 2.0, item_w, 26.0);
    let tab1 = Rect::new(
        tab0.right + 2.0,
        track.top + 2.0,
        (track.right - 2.0).max(tab0.right + 3.0),
        track.bottom - 2.0,
    );
    let switcher = if options_body.width() - track.width() >= 92.0 {
        let w = (options_body.width() - track.width() - 8.0).min(184.0);
        Some(Rect::from_size(
            options_body.right - w,
            options_body.top,
            w,
            30.0,
        ))
    } else {
        None
    };
    (track, tab0, tab1, switcher)
}

/// Prefixes and units sit outside the editable text bounds.
pub(super) fn preference_text_padding(field: super::Field) -> f32 {
    match field {
        super::Field::CardX
        | super::Field::CardY
        | super::Field::CardWidth
        | super::Field::CardHeight => 0.0,
        super::Field::Limit => 6.0,
        _ => 8.0,
    }
}

pub(super) fn preference_text_rect(rect: Rect, field: super::Field) -> Rect {
    if matches!(
        field,
        super::Field::CardX
            | super::Field::CardY
            | super::Field::CardWidth
            | super::Field::CardHeight
    ) {
        let cap_w = 24.0_f32.min((rect.width() * 0.30).max(16.0));
        let unit_w = if rect.width() >= 86.0 { 26.0 } else { 0.0 };
        Rect::new(
            rect.left + 1.0 + cap_w + 5.0,
            rect.top + 2.0,
            (rect.right - unit_w - 5.0).max(rect.left + 1.0 + cap_w + 6.0),
            rect.bottom - 2.0,
        )
    } else {
        rect
    }
}

/// 每张侧栏卡片的绘制与命中测试共用的几何契约。
pub(super) struct CardRowLayout {
    pub title: Rect,
    pub status: Rect,
    pub controls: Vec<(Rect, Hit)>,
}

pub(super) fn card_row_layout(row: Rect, index: usize) -> CardRowLayout {
    let title = Rect::new(
        row.left + 44.0,
        row.top + 8.0,
        row.right - 8.0,
        row.top + 32.0,
    );
    let status = Rect::new(
        row.left + 12.0,
        row.top + 36.0,
        row.right - 78.0,
        row.top + 60.0,
    );
    let mut controls = vec![
        (
            Rect::from_size(row.right - 74.0, row.top + 32.0, ACTION_SIZE, ACTION_SIZE),
            Hit::CardLock(index),
        ),
        (
            Rect::from_size(row.right - 38.0, row.top + 32.0, ACTION_SIZE, ACTION_SIZE),
            Hit::CardVisible(index),
        ),
    ];
    let cell = (row.width() - 4.0).max(1.0) / 6.0;
    let size = ACTION_SIZE.min(cell).max(1.0);
    for (i, hit) in [
        Hit::CardLocate(index),
        Hit::CardExport(index),
        Hit::CardDuplicate(index),
        Hit::CardUp(index),
        Hit::CardDown(index),
        Hit::CardDelete(index),
    ]
    .into_iter()
    .enumerate()
    {
        controls.push((
            Rect::from_size(
                row.left + 2.0 + i as f32 * cell + (cell - size) / 2.0,
                row.bottom - 38.0,
                size,
                ACTION_SIZE,
            ),
            hit,
        ));
    }
    CardRowLayout {
        title,
        status,
        controls,
    }
}

/// 展开态「切换当前分页模块」面板网格布局（支持滚动，兼容窄窗口）。
pub(super) fn module_switcher_chips(
    options_body: Rect,
    scroll: f32,
) -> (Rect, Rect, f32, Vec<(Rect, ModuleKind)>) {
    let card_top = options_body.top + 38.0;
    let pad = if options_body.width() >= 280.0 {
        CARD_PAD_X
    } else {
        8.0
    };
    let inner_left = options_body.left + pad;
    let inner_right = (options_body.right - pad).max(inner_left + 1.0);
    let inner_w = inner_right - inner_left;
    let cols = if inner_w >= 460.0 {
        4
    } else if inner_w >= 300.0 {
        3
    } else if inner_w >= 170.0 {
        2
    } else {
        1
    };
    let gap = 6.0;
    let cell_w = ((inner_w - gap * (cols - 1) as f32) / cols as f32).max(1.0);
    let row_h = 32.0;
    const PRIORITY: &[ModuleKind] = &[
        ModuleKind::Home,
        ModuleKind::Schedule,
        ModuleKind::Knowledge,
        ModuleKind::Document,
        ModuleKind::Shortcuts,
        ModuleKind::Folder,
        ModuleKind::Clock,
        ModuleKind::Pomodoro,
        ModuleKind::Ai,
        ModuleKind::QuickNote,
        ModuleKind::Custom,
    ];
    let mut ordered = Vec::with_capacity(ModuleKind::ALL.len());
    for m in PRIORITY
        .iter()
        .copied()
        .chain(ModuleKind::ALL.iter().copied())
    {
        if super::model::module_available(m) && !ordered.contains(&m) {
            ordered.push(m);
        }
    }
    let rows = ordered.len().div_ceil(cols);
    let grid_h = rows as f32 * row_h + rows.saturating_sub(1) as f32 * gap;
    let natural_card_bottom = card_top + 48.0 + grid_h + 12.0;
    let card_bottom = natural_card_bottom
        .min(options_body.bottom)
        .max(card_top + 56.0);
    let card = Rect::new(options_body.left, card_top, options_body.right, card_bottom);
    let clip = Rect::new(
        card.left + 2.0,
        (card.top + 40.0).min(card.bottom),
        card.right - 2.0,
        (card.bottom - 4.0).max(card.top + 40.0),
    );
    let content_h = grid_h + 16.0;
    let max_scroll = ScrollState::new(content_h, clip.height()).max_offset();
    let clamped_scroll = ScrollState::from_max(max_scroll).clamp(scroll);
    let grid_top = card.top + 48.0 - clamped_scroll;
    let mut chips = Vec::with_capacity(ordered.len());
    for (i, module) in ordered.into_iter().enumerate() {
        let top = grid_top + (i / cols) as f32 * (row_h + gap);
        let left = inner_left + (i % cols) as f32 * (cell_w + gap);
        let right = if i % cols == cols - 1 {
            inner_right
        } else {
            (left + cell_w).min(inner_right)
        };
        chips.push((
            Rect::new(left, top, right.max(left + 1.0), top + row_h),
            module,
        ));
    }
    (card, clip, max_scroll, chips)
}

pub(super) struct ScopeFooterLayout {
    pub card: Rect,
    pub pad: f32,
    pub limit_row_top: f32,
    pub limit_all: Rect,
    pub limit_capsule: Rect,
    pub limit_minus: Rect,
    pub limit_value: Rect,
    pub limit_plus: Rect,
    pub source_row_top: Option<f32>,
    pub source_box: Option<Rect>,
    pub source_clear: Option<Rect>,
    pub route_row_top: Option<f32>,
    pub route_track: Option<Rect>,
    pub route_items: [Option<Rect>; 2],
    pub folder_hint: Option<Rect>,
}

pub(super) fn scope_footer_height(has_source: bool, is_folder: bool) -> f32 {
    if is_folder {
        86.0
    } else if has_source {
        140.0
    } else {
        98.0
    }
}

pub(super) fn scope_footer_layout(
    options_body: Rect,
    footer_top: f32,
    has_source: bool,
    is_folder: bool,
) -> ScopeFooterLayout {
    let pad = if options_body.width() >= 280.0 {
        CARD_PAD_X
    } else {
        8.0
    };
    let left = options_body.left + pad;
    let right = (options_body.right - pad).max(left + 1.0);
    let inner_w = right - left;

    let card_top = footer_top + 6.0;
    let limit_row_top = card_top + 10.0;
    let cap_w = 124.0_f32.min((inner_w * 0.48).max(84.0)).min(inner_w);
    let limit_capsule = Rect::from_size(right - cap_w, limit_row_top, cap_w, 28.0);
    let limit_minus = Rect::from_size(limit_capsule.left, limit_row_top, 28.0, 28.0);
    let limit_plus = Rect::from_size(
        (limit_capsule.right - 28.0).max(limit_minus.right),
        limit_row_top,
        28.0,
        28.0,
    );
    let limit_value = Rect::new(
        limit_minus.right,
        limit_row_top,
        limit_plus.left.max(limit_minus.right + 1.0),
        limit_row_top + 28.0,
    );
    let all_w = 52.0_f32.min((limit_capsule.left - left - 6.0).max(32.0));
    let limit_all = Rect::from_size(
        (limit_capsule.left - 6.0 - all_w).max(left),
        limit_row_top,
        all_w,
        28.0,
    );

    if is_folder {
        let hint = Rect::new(left, limit_row_top + 36.0, right, limit_row_top + 62.0);
        let card = Rect::new(
            options_body.left,
            card_top,
            options_body.right,
            limit_row_top + 70.0,
        );
        return ScopeFooterLayout {
            card,
            pad,
            limit_row_top,
            limit_all,
            limit_capsule,
            limit_minus,
            limit_value,
            limit_plus,
            source_row_top: None,
            source_box: None,
            source_clear: None,
            route_row_top: None,
            route_track: None,
            route_items: [None, None],
            folder_hint: Some(hint),
        };
    }

    let (source_row_top, source_box, source_clear) = if has_source {
        let s_top = limit_row_top + 40.0;
        let label_reserve = if inner_w >= 300.0 { 76.0 } else { 0.0 };
        let s_left = left + label_reserve;
        let clear = Rect::from_size((right - 28.0).max(s_left), s_top + 1.0, 28.0, 28.0);
        let box_rect = Rect::new(
            s_left,
            s_top,
            (clear.left - 6.0).max(s_left + 1.0),
            s_top + 30.0,
        );
        (Some(s_top), Some(box_rect), Some(clear))
    } else {
        (None, None, None)
    };

    let route_row_top = if has_source {
        limit_row_top + 82.0
    } else {
        limit_row_top + 40.0
    };
    let route_label_reserve = if inner_w >= 280.0 { 76.0 } else { 0.0 };
    let route_avail = (inner_w - route_label_reserve).max(4.0);
    let track_w = route_avail.min(228.0);
    let track = Rect::from_size(right - track_w, route_row_top, track_w, 28.0);
    let half = (track.width() * 0.5).max(1.0);
    let item0 = Rect::from_size(track.left, route_row_top, half, 28.0);
    let item1 = Rect::new(
        item0.right,
        route_row_top,
        track.right.max(item0.right + 1.0),
        route_row_top + 28.0,
    );
    let card = Rect::new(
        options_body.left,
        card_top,
        options_body.right,
        route_row_top + 38.0,
    );

    ScopeFooterLayout {
        card,
        pad,
        limit_row_top,
        limit_all,
        limit_capsule,
        limit_minus,
        limit_value,
        limit_plus,
        source_row_top,
        source_box,
        source_clear,
        route_row_top: Some(route_row_top),
        route_track: Some(track),
        route_items: [Some(item0), Some(item1)],
        folder_hint: None,
    }
}

#[derive(Debug, Clone)]
pub struct Layout {
    toolbar_cards: Vec<usize>,
    pub(super) desktop_mode: u8,
    pub modal: bool,
    pub appearance_open: bool,
    pub viewport: Rect,
    pub frame: Rect,
    pub header: Rect,
    pub cards_pane: Rect,
    pub cards_body: Rect,
    pub right_pane: Rect,
    pub right_body: Rect,
    pub preview_pane: Rect,
    /// Appearance controls, text and sliders share this scrolled origin.
    pub appearance_body: Rect,
    pub studio_canvas: Rect,
    pub studio_inspector: Rect,
    pub card_name: Rect,
    pub page_name: Rect,
    pub page_tabs: Rect,
    pub modules_body: Rect,
    pub options_body: Rect,
    pub options_view: Rect,
    pub options_footer_top: f32,
    pub footer: Rect,
    pub controls: Vec<(Rect, Hit)>,
    pub(super) paint_controls: Vec<(Rect, Hit)>,
    pub card_rows: Vec<(Rect, usize)>,
    pub page_rows: Vec<(Rect, usize)>,
    pub module_rows: Vec<(Rect, ModuleKind)>,
    pub option_rows: Vec<(Rect, usize)>,
    pub cards_max_scroll: f32,
    pub modules_max_scroll: f32,
    pub options_max_scroll: f32,
    pub pages_max_scroll: f32,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if let Some((_, hit)) =
            HitList::new(&self.controls).last_at_where(x, y, |hit| self.control_visible(*hit, x, y))
        {
            return Some(match hit {
                Hit::OpacityTrack(_) => {
                    Hit::OpacityTrack(super::appearance::track_hit_value_for_mode(
                        self.appearance_body,
                        self.desktop_mode,
                        0,
                        x,
                    ))
                }
                Hit::FontSizeTrack(_) => {
                    Hit::FontSizeTrack(super::appearance::track_hit_value_for_mode(
                        self.appearance_body,
                        self.desktop_mode,
                        1,
                        x,
                    ))
                }
                Hit::CornerRadiusTrack(_) => {
                    Hit::CornerRadiusTrack(super::appearance::track_hit_value_for_mode(
                        self.appearance_body,
                        self.desktop_mode,
                        2,
                        x,
                    ))
                }
                other => *other,
            });
        }
        if self.modal {
            return None;
        }
        if self.cards_body.contains(x, y) {
            if let Some((_, index)) = HitList::new(&self.card_rows).first_at(x, y) {
                return Some(Hit::Card(*index));
            }
        }
        if self.page_tabs.contains(x, y) && x < self.page_tabs.right - 102.0 {
            if let Some((_, index)) = HitList::new(&self.page_rows).first_at(x, y) {
                return Some(Hit::Page(*index));
            }
        }
        if self.modules_body.contains(x, y) {
            if let Some((_, module)) = HitList::new(&self.module_rows).first_at(x, y) {
                return Some(Hit::Module(*module));
            }
        }
        (self.viewport.contains(x, y) && !self.frame.contains(x, y)).then_some(Hit::Backdrop)
    }

    pub(super) fn control_visible(&self, hit: Hit, x: f32, y: f32) -> bool {
        match hit {
            Hit::Card(_) => self.cards_body.contains(x, y),
            Hit::CardDelete(i)
            | Hit::CardUp(i)
            | Hit::CardDown(i)
            | Hit::CardExport(i)
            | Hit::CardLocate(i)
            | Hit::CardDuplicate(i) => {
                self.toolbar_cards.contains(&i)
                    && self.cards_body.contains(x, y)
                    && self
                        .card_rows
                        .iter()
                        .any(|(row, index)| *index == i && row.contains(x, y))
            }
            Hit::CardVisible(_) | Hit::CardLock(_) => {
                self.cards_body.contains(x, y) || self.right_body.contains(x, y)
            }
            Hit::Page(_) | Hit::PageDelete(_) | Hit::PageName => {
                self.page_tabs.contains(x, y) && x < self.page_tabs.right - 102.0
            }
            Hit::Module(_) => self.modules_body.contains(x, y),
            Hit::Studio(super::studio::Command::Select(_) | super::studio::Command::Resize(_)) => {
                self.studio_canvas.contains(x, y)
            }
            Hit::Studio(super::studio::Command::DismissPicker) => self.right_body.contains(x, y),
            Hit::Studio(_) if self.studio_inspector.contains(x, y) => {
                let r = self.studio_inspector;
                r.contains(x, y) && y >= r.top + 32.0
            }
            Hit::EditPreference(super::Field::Studio(_)) => {
                let r = self.studio_inspector;
                r.contains(x, y) && y >= r.top + 32.0
            }
            Hit::ShortcutSelect(_)
            | Hit::ShortcutDelete
            | Hit::ShortcutMove(_)
            | Hit::ItemColor(..)
            | Hit::ResetItemColor(..)
            | Hit::EditPreference(
                super::Field::ShortcutName(_)
                | super::Field::ShortcutTarget(_)
                | super::Field::FolderPath
                | super::Field::FolderFilter
                | super::Field::Utility,
            )
            | Hit::FolderChoose
            | Hit::FolderSort
            | Hit::FolderToggleHidden
            | Hit::Option(_)
            | Hit::Preference(..)
            | Hit::AddGroup
            | Hit::RemoveGroup(_)
            | Hit::PageModule(_) => self.options_view.contains(x, y),
            Hit::EditPreference(super::Field::GroupName(_) | super::Field::GroupRule(_)) => {
                self.options_view.contains(x, y)
            }
            Hit::Opacity(_)
            | Hit::OpacityTrack(_)
            | Hit::FontSize(_)
            | Hit::FontSizeTrack(_)
            | Hit::CornerRadius(_)
            | Hit::CornerRadiusTrack(_)
            | Hit::FontColor(_)
            | Hit::FontCustom
            | Hit::BackgroundColor(_)
            | Hit::BackgroundCustom
            | Hit::Spacing(_)
            | Hit::ToggleDetails
            | Hit::ToggleSeparators
            | Hit::ToggleBorder
            | Hit::ToggleSidebar
            | Hit::CardSize(_)
            | Hit::DesktopMode(_)
            | Hit::EditPreference(
                super::Field::CardX
                | super::Field::CardY
                | super::Field::CardWidth
                | super::Field::CardHeight,
            ) => self.options_view.contains(x, y),
            Hit::DockEdge(_) | Hit::DockAlign(_) | Hit::QuickPlace(_) => {
                (!self.preview_pane.is_empty() && self.preview_pane.contains(x, y))
                    || self.options_view.contains(x, y)
            }
            Hit::LocateSelected => {
                (!self.preview_pane.is_empty() && self.preview_pane.contains(x, y))
                    || self.options_view.contains(x, y)
            }
            Hit::PreviewMap => {
                (!self.preview_pane.is_empty() && self.preview_pane.contains(x, y))
                    || (self.preview_pane.is_empty()
                        && self.appearance_open
                        && self.options_view.contains(x, y))
            }
            Hit::ToggleModuleSwitcher | Hit::PreferencesTab(_) => self.options_body.contains(x, y),
            Hit::CardName => self.right_body.contains(x, y),
            Hit::LimitUp
            | Hit::LimitDown
            | Hit::LimitAll
            | Hit::EditPreference(super::Field::Limit)
            | Hit::Source
            | Hit::ClearSources
            | Hit::Route(_) => self.options_body.contains(x, y),
            _ => self.frame.contains(x, y),
        }
    }

    pub fn bars(
        &self,
        state: &State,
    ) -> Vec<(super::ScrollTarget, crate::ui::overlay_scrollbar::Bar)> {
        state.bars(self)
    }
}

pub fn layout(state: &State, viewport: Rect) -> Layout {
    let width = 1160.0_f32.min((viewport.width() - 16.0).max(1.0));
    let height = 820.0_f32.min((viewport.height() - 16.0).max(1.0));
    let frame = if state.embedded {
        viewport
    } else {
        Rect::from_size(
            (viewport.left + viewport.right - width) / 2.0,
            (viewport.top + viewport.bottom - height) / 2.0,
            width,
            height,
        )
    };
    let width = frame.width();
    let header = Rect::new(
        frame.left,
        frame.top,
        frame.right,
        (frame.top + 60.0).min(frame.bottom),
    );
    let footer = Rect::new(
        frame.left,
        (frame.bottom - 54.0).max(header.bottom),
        frame.right,
        frame.bottom,
    );
    let cards_width = if width < 960.0 { 220.0 } else { 244.0 };
    let cards_pane = Rect::new(
        frame.left,
        header.bottom,
        (frame.left + cards_width).min(frame.right),
        footer.top,
    );
    let show_preview_pane = width >= 780.0
        && state.creating.is_none()
        && state.selected_card.is_some()
        && state.editor_tab != 2;
    let preview_pane = if show_preview_pane {
        let preview_w = (width * 0.30).round().clamp(248.0, 352.0);
        Rect::new(
            frame.right - preview_w,
            header.bottom,
            frame.right,
            footer.top,
        )
    } else {
        Rect::default()
    };
    let right_edge = if show_preview_pane {
        preview_pane.left
    } else {
        frame.right
    };
    let right_pane = Rect::new(cards_pane.right, header.bottom, right_edge, footer.top);
    let cards_body = cards_pane.inset(Edges {
        left: 12.0,
        top: 52.0,
        right: 12.0,
        bottom: 54.0,
    });
    let right_body = right_pane.inset(Edges {
        left: 18.0,
        top: 12.0,
        right: 18.0,
        bottom: 12.0,
    });

    let desktop_mode = state
        .selected_card_ref()
        .map(super::preview::desktop_mode)
        .unwrap_or(0);

    let mut controls = Vec::new();
    let toolbar_y = header.top + (header.height() - ACTION_SIZE) / 2.0;
    let new_card_w = if width >= 640.0 { 104.0 } else { ACTION_SIZE };
    let toolbar_hits: &[(Hit, f32)] = if state.embedded {
        &[
            (Hit::NewCard, new_card_w),
            (Hit::Import, ACTION_SIZE),
            (Hit::ExportAll, ACTION_SIZE),
        ]
    } else {
        &[
            (Hit::NewCard, new_card_w),
            (Hit::Import, ACTION_SIZE),
            (Hit::ExportAll, ACTION_SIZE),
            (Hit::Close, ACTION_SIZE),
        ]
    };
    let toolbar_width = toolbar_hits
        .iter()
        .map(|(_, w)| w + ACTION_GAP)
        .sum::<f32>()
        - ACTION_GAP;
    let mut toolbar_left = (frame.right - 18.0 - toolbar_width).max(frame.left + 8.0);
    for (hit, item_w) in toolbar_hits.iter().copied() {
        let clamped_w = item_w.min((frame.right - toolbar_left).max(1.0));
        controls.push((
            Rect::from_size(toolbar_left, toolbar_y, clamped_w, ACTION_SIZE),
            hit,
        ));
        toolbar_left += clamped_w + ACTION_GAP;
    }

    let mut card_rows = Vec::new();
    let card_content_height = state.config.cards.len() as f32 * CARD_ROW_HEIGHT
        + if state.config.cards.is_empty() {
            0.0
        } else {
            SCROLL_END_SPACE
        };
    let cards_max_scroll = ScrollState::new(card_content_height, cards_body.height()).max_offset();
    let cards_scroll = ScrollState::from_max(cards_max_scroll).clamp(state.cards_scroll);
    for i in 0..state.config.cards.len() {
        let row = Rect::from_size(
            cards_body.left,
            cards_body.top + i as f32 * CARD_ROW_HEIGHT - cards_scroll,
            cards_body.width(),
            CARD_ROW_HEIGHT - 8.0,
        );
        card_rows.push((row, i));
        controls.push((row, Hit::Card(i)));
        controls.extend(card_row_layout(row, i).controls);
    }
    controls.push((
        Rect::from_size(
            cards_pane.left + 12.0,
            cards_pane.bottom - 44.0,
            cards_pane.width() - 24.0,
            ACTION_SIZE,
        ),
        Hit::HideAll,
    ));

    // 顶部编辑栏：左侧紧凑标题编辑框 + 右侧状态胶囊，第二行为「外观 / 分页」凹槽分段栏。
    let status_rects = state
        .selected_card
        .map(|i| editor_status_rects(right_body, i));
    let status_left = status_rects
        .as_ref()
        .map(|arr| arr[0].0.left)
        .unwrap_or(right_body.right);
    let name_avail = (status_left - right_body.left - 10.0).max(48.0);
    let card_name = Rect::from_size(
        right_body.left,
        right_body.top + 4.0,
        name_avail.min(268.0).min(right_body.width().max(1.0)),
        32.0,
    );
    if state.selected_card.is_some() && state.creating.is_none() {
        controls.push((card_name, Hit::CardName));
        if let Some(arr) = status_rects {
            controls.extend(arr);
        }
        let count = if super::studio::enabled(state) { 3 } else { 2 };
        for i in 0..count {
            controls.push((
                editor_tab_rect(right_body, i, count),
                Hit::EditorTab(i as u8),
            ));
        }
    }

    let appearance_open = state.editor_tab == 0;
    let mut page_rows = Vec::new();
    let page_tabs = Rect::new(
        right_body.left,
        right_body.top + 86.0,
        right_body.right,
        (right_body.top + 122.0).min(right_body.bottom),
    );
    let page_count = state.selected_card_ref().map_or(0, |c| c.pages.len());
    let page_cell = if page_count == 0 {
        0.0
    } else {
        ((page_tabs.width() - 106.0) / page_count as f32).clamp(78.0, 146.0)
    };
    let pages_content_width = page_count as f32 * page_cell;
    let pages_max_scroll =
        ScrollState::new(pages_content_width, page_tabs.width() - 106.0).max_offset();
    let page_scroll = ScrollState::from_max(pages_max_scroll).clamp(state.page_scroll);
    for i in 0..page_count {
        let rect = Rect::from_size(
            page_tabs.left + 2.0 + i as f32 * page_cell - page_scroll,
            page_tabs.top + 2.0,
            (page_cell - 4.0).max(1.0),
            32.0,
        );
        page_rows.push((rect, i));
        controls.push((rect, Hit::Page(i)));
        controls.push((
            Rect::from_size(rect.right - 28.0, rect.top + 2.0, 26.0, 28.0),
            Hit::PageDelete(i),
        ));
    }
    controls.push((
        Rect::from_size(
            page_tabs.right - ACTION_SIZE,
            page_tabs.top + 2.0,
            ACTION_SIZE,
            ACTION_SIZE,
        ),
        Hit::AddPage,
    ));
    if let Some(i) = state.selected_page {
        controls.push((
            Rect::from_size(
                page_tabs.right - 100.0,
                page_tabs.top + 2.0,
                30.0,
                ACTION_SIZE,
            ),
            if pages_max_scroll > 0.0 {
                Hit::PageScroll(-1)
            } else {
                Hit::PageUp(i)
            },
        ));
        controls.push((
            Rect::from_size(
                page_tabs.right - 66.0,
                page_tabs.top + 2.0,
                30.0,
                ACTION_SIZE,
            ),
            if pages_max_scroll > 0.0 {
                Hit::PageScroll(1)
            } else {
                Hit::PageDown(i)
            },
        ));
    }

    let module_top = if state.creating.is_some() {
        right_body.top + 54.0
    } else if appearance_open {
        right_body.top + 84.0
    } else {
        right_body.top + 130.0
    };
    let modules_body = if state.creating.is_some() {
        Rect::new(
            right_body.left,
            module_top,
            right_body.right,
            right_body.bottom,
        )
    } else {
        Rect::default()
    };
    let mut options_body = Rect::new(
        right_body.left,
        module_top.min(right_body.bottom),
        right_body.right,
        right_body.bottom,
    );
    let page_name = page_rows
        .iter()
        .find(|(_, i)| Some(*i) == state.selected_page)
        .map(|(r, _)| Rect::new(r.left, r.top, (r.right - 28.0).max(r.left + 1.0), r.bottom))
        .unwrap_or_default();
    if state.focus_field == Some(super::Field::PageName) {
        controls.push((page_name, Hit::PageName));
    }

    let modules = ModuleKind::ALL;
    let module_cols = if state.embedded && modules_body.width() >= 850.0 {
        4
    } else if modules_body.width() >= 650.0 {
        3
    } else if modules_body.width() >= 300.0 {
        2
    } else {
        1
    };
    let module_cell_w =
        ((modules_body.width() - (module_cols as f32 - 1.0) * 8.0) / module_cols as f32).max(1.0);
    let module_content_height =
        modules.len().div_ceil(module_cols) as f32 * MODULE_ROW_HEIGHT + SCROLL_END_SPACE;
    let modules_max_scroll =
        ScrollState::new(module_content_height, modules_body.height()).max_offset();
    let modules_scroll = ScrollState::from_max(modules_max_scroll).clamp(state.modules_scroll);
    let mut module_rows = Vec::new();
    for (i, module) in modules
        .iter()
        .copied()
        .enumerate()
        .filter(|_| state.creating.is_some())
    {
        let row = Rect::from_size(
            modules_body.left + (i % module_cols) as f32 * (module_cell_w + 8.0),
            modules_body.top + (i / module_cols) as f32 * MODULE_ROW_HEIGHT - modules_scroll,
            module_cell_w,
            MODULE_ROW_HEIGHT - 8.0,
        );
        module_rows.push((row, module));
        controls.push((row, Hit::Module(module)));
    }

    // 分页二级工具栏：「展示内容 | 显示设置」凹槽分段开关 + 右侧「当前模块 · 更换」按钮。
    let (_, pref_tab0, pref_tab1, switcher_btn) = options_toolbar_rects(options_body);
    controls.push((pref_tab0, Hit::PreferencesTab(false)));
    controls.push((pref_tab1, Hit::PreferencesTab(true)));
    if state.selected_page.is_some() {
        if let Some(btn) = switcher_btn {
            controls.push((btn, Hit::ToggleModuleSwitcher));
        }
    }

    let field_count = if appearance_open {
        super::preferences::count(state)
    } else {
        state.selected_page_ref().map_or(0, |p| {
            if !state.preferences_mode && super::model::interactive(p.module) {
                0
            } else if state.preferences_mode {
                super::preferences::count(state)
            } else {
                super::model::fields_for(p.module).len()
            }
        })
    };
    let has_source = state.selected_page_ref().is_some_and(|p| p.has_source());
    let is_folder_page = state
        .selected_page_ref()
        .is_some_and(|p| p.module == ModuleKind::Folder);

    let option_columns = if !state.preferences_mode
        && !appearance_open
        && options_body.width() >= 520.0
        && state
            .selected_page_ref()
            .is_some_and(|p| p.module == ModuleKind::Home)
    {
        2
    } else {
        1
    };
    let option_height = if appearance_open {
        APPEARANCE_PREF_ROW_H
    } else if state.preferences_mode {
        44.0
    } else {
        OPTION_ROW_HEIGHT
    };

    let options_fixed_height = if appearance_open {
        0.0
    } else {
        scope_footer_height(has_source, is_folder_page)
    };
    let max_footer_top = (options_body.bottom - options_fixed_height).max(options_body.top);
    let sub_content_top = options_body.top + if appearance_open { 0.0 } else { 38.0 };
    let options_footer_top = if appearance_open {
        max_footer_top
    } else if state.preferences_mode {
        let natural_h = (field_count as f32 * option_height + 24.0).max(52.0);
        (sub_content_top + natural_h)
            .min(max_footer_top)
            .max(options_body.top)
    } else {
        let natural_rows_h =
            (field_count.div_ceil(option_columns) as f32 * option_height + 8.0).max(56.0);
        (sub_content_top + natural_rows_h)
            .min(max_footer_top)
            .max(options_body.top)
    };
    let mut options_view = Rect::new(
        options_body.left,
        sub_content_top.min(options_footer_top),
        options_body.right,
        options_footer_top,
    );
    let appearance_height = if appearance_open {
        super::appearance::content_height_for(state, right_body, preview_pane.is_empty())
    } else {
        0.0
    };
    let appearance_pref_extra = if appearance_open && field_count > 0 {
        APPEARANCE_PREF_HEADER_H + 8.0
    } else if !appearance_open && state.preferences_mode && field_count > 0 {
        24.0
    } else {
        0.0
    };
    let mut options_max_scroll = ScrollState::new(
        appearance_height
            + appearance_pref_extra
            + field_count.div_ceil(option_columns) as f32 * option_height
            + SCROLL_END_SPACE,
        options_view.height(),
    )
    .max_offset();
    let options_scroll = ScrollState::from_max(options_max_scroll).clamp(state.options_scroll);
    let appearance_body = Rect::new(
        right_body.left,
        options_view.top - options_scroll,
        right_body.right,
        right_body.bottom - options_scroll,
    );
    if appearance_open && state.creating.is_none() && state.selected_card.is_some() {
        controls.extend(super::appearance::controls_for(state, appearance_body));
        if preview_pane.is_empty() {
            if let Some(inline_rect) = super::appearance::inline_preview_rect(appearance_body) {
                let map_work = super::preview::inline_map_work_rect(inline_rect, state.work_area);
                if !map_work.is_empty() {
                    controls.push((map_work, Hit::PreviewMap));
                }
            }
        }
    }

    let mut option_rows = Vec::new();
    let option_top = options_view.top
        + appearance_height
        + if appearance_open && field_count > 0 {
            APPEARANCE_PREF_HEADER_H
        } else if !appearance_open && state.preferences_mode && field_count > 0 {
            6.0
        } else {
            0.0
        }
        - options_scroll;
    for i in 0..field_count {
        let row_h = if appearance_open || state.preferences_mode {
            option_height - 2.0
        } else {
            option_height - 6.0
        };
        let row = Rect::from_size(
            options_body.left
                + (i % option_columns) as f32 * (options_body.width() + 8.0)
                    / option_columns as f32,
            option_top + (i / option_columns) as f32 * option_height,
            (options_body.width() - 8.0 * (option_columns - 1) as f32) / option_columns as f32,
            row_h,
        );
        option_rows.push((row, i));
        let option_count = if state.preferences_mode || appearance_open {
            0
        } else {
            state
                .selected_page_ref()
                .map_or(0, |p| super::model::fields_for(p.module).len())
        };
        if i < option_count {
            controls.push((row, Hit::Option(i)));
        } else {
            controls.extend(super::preferences::controls(state, row, i - option_count));
        }
    }

    let scope = scope_footer_layout(options_body, options_footer_top, has_source, is_folder_page);
    controls.push((scope.limit_all, Hit::LimitAll));
    controls.push((scope.limit_minus, Hit::LimitDown));
    controls.push((scope.limit_value, Hit::EditPreference(super::Field::Limit)));
    controls.push((scope.limit_plus, Hit::LimitUp));
    if let Some(source_box) = scope.source_box {
        controls.push((source_box, Hit::Source));
    }
    if let Some(source_clear) = scope.source_clear {
        controls.push((source_clear, Hit::ClearSources));
    }
    for (route, rect_opt) in ROUTES.iter().copied().zip(scope.route_items) {
        if let Some(rect) = rect_opt {
            controls.push((rect, Hit::Route(route)));
        }
    }

    let footer_y = footer.top + (footer.height() - ACTION_SIZE) / 2.0;
    let save_width = if frame.width() >= 410.0 {
        88.0
    } else {
        ACTION_SIZE
    };
    let footer_hits: &[(Hit, f32)] = if frame.width() >= 420.0 {
        if state.embedded {
            &[(Hit::Cancel, 80.0), (Hit::SaveKeepOpen, 88.0)]
        } else {
            &[
                (Hit::Cancel, 78.0),
                (Hit::SaveKeepOpen, 88.0),
                (Hit::Save, 124.0),
            ]
        }
    } else if state.embedded {
        &[(Hit::Cancel, ACTION_SIZE), (Hit::SaveKeepOpen, save_width)]
    } else {
        &[
            (Hit::Cancel, ACTION_SIZE),
            (Hit::SaveKeepOpen, save_width),
            (Hit::Save, ACTION_SIZE),
        ]
    };
    let footer_width = footer_hits.iter().map(|(_, w)| w + ACTION_GAP).sum::<f32>() - ACTION_GAP;
    let mut footer_left = footer.right - 18.0 - footer_width;
    for (hit, width) in footer_hits {
        controls.push((
            Rect::from_size(footer_left, footer_y, *width, ACTION_SIZE),
            *hit,
        ));
        footer_left += width + ACTION_GAP;
    }

    if appearance_open {
        controls.retain(|(_, h)| {
            !matches!(
                h,
                Hit::Page(_)
                    | Hit::PageDelete(_)
                    | Hit::PageUp(_)
                    | Hit::PageDown(_)
                    | Hit::PageName
                    | Hit::AddPage
                    | Hit::PageScroll(_)
                    | Hit::PreferencesTab(_)
                    | Hit::ToggleModuleSwitcher
                    | Hit::PageModule(_)
                    | Hit::Option(_)
                    | Hit::LimitUp
                    | Hit::LimitDown
                    | Hit::LimitAll
                    | Hit::EditPreference(super::Field::Limit)
                    | Hit::Source
                    | Hit::ClearSources
                    | Hit::Route(_)
            )
        });
        page_rows.clear();
    } else {
        controls.retain(|(_, h)| !matches!(h, Hit::CardSize(_) | Hit::DesktopMode(_)));
    }

    if state.editor_tab == 1 && state.creating.is_none() && state.module_switcher_open {
        controls.retain(|(_, h)| {
            !matches!(
                h,
                Hit::Option(_)
                    | Hit::Preference(..)
                    | Hit::ItemColor(..)
                    | Hit::ResetItemColor(..)
                    | Hit::AddGroup
                    | Hit::RemoveGroup(_)
                    | Hit::EditPreference(
                        super::Field::GroupName(_)
                            | super::Field::GroupRule(_)
                            | super::Field::Limit
                            | super::Field::FolderPath
                            | super::Field::FolderFilter
                            | super::Field::Utility
                            | super::Field::ShortcutName(_)
                            | super::Field::ShortcutTarget(_)
                    )
                    | Hit::LimitUp
                    | Hit::LimitDown
                    | Hit::LimitAll
                    | Hit::Source
                    | Hit::ClearSources
                    | Hit::Route(_)
            )
        });
        option_rows.clear();
        let (_, clip, max_scroll, chips) =
            module_switcher_chips(options_body, state.options_scroll);
        options_view = clip;
        options_max_scroll = max_scroll;
        controls.extend(chips.into_iter().map(|(r, m)| (r, Hit::PageModule(m))));
    } else {
        if state.editor_tab == 1
            && state
                .selected_page_ref()
                .is_some_and(|p| super::model::interactive(p.module))
        {
            controls.retain(|(_, h)| {
                !matches!(
                    h,
                    Hit::Option(_)
                        | Hit::LimitUp
                        | Hit::LimitDown
                        | Hit::LimitAll
                        | Hit::EditPreference(super::Field::Limit)
                        | Hit::Source
                        | Hit::ClearSources
                        | Hit::Route(_)
                )
            });
            if !state.preferences_mode {
                option_rows.clear();
            }
        }
        if state.editor_tab == 1
            && state.creating.is_none()
            && state
                .selected_page_ref()
                .is_some_and(|p| p.module == ModuleKind::Shortcuts)
        {
            controls.retain(|(_, h)| {
                !matches!(
                    h,
                    Hit::LimitUp
                        | Hit::LimitDown
                        | Hit::LimitAll
                        | Hit::EditPreference(super::Field::Limit)
                        | Hit::Source
                        | Hit::ClearSources
                        | Hit::Route(_)
                        | Hit::Option(_)
                )
            });
            options_view.bottom = options_body.bottom;
            options_max_scroll = ScrollState::new(
                field_count as f32 * option_height + SCROLL_END_SPACE,
                options_view.height(),
            )
            .max_offset();
            if !state.preferences_mode {
                option_rows.clear();
                options_max_scroll = ScrollState::new(
                    super::shortcuts::height(state, options_view) + SCROLL_END_SPACE,
                    options_view.height(),
                )
                .max_offset();
                controls.extend(super::shortcuts::controls(state, options_view));
            }
        }
        if state.editor_tab == 1
            && state.creating.is_none()
            && !state.preferences_mode
            && state
                .selected_page_ref()
                .is_some_and(|p| p.module == ModuleKind::Folder)
        {
            controls.retain(|(_, h)| {
                !matches!(
                    h,
                    Hit::LimitUp
                        | Hit::LimitDown
                        | Hit::LimitAll
                        | Hit::EditPreference(super::Field::Limit)
                        | Hit::Source
                        | Hit::ClearSources
                        | Hit::Route(_)
                        | Hit::Option(_)
                )
            });
            options_view.bottom = options_body.bottom;
            option_rows.clear();
            options_max_scroll = ScrollState::new(
                super::folder::height(state, options_view) + SCROLL_END_SPACE,
                options_view.height(),
            )
            .max_offset();
            controls.extend(super::folder::controls(state, options_view));
        }
        if state.editor_tab == 1
            && state.creating.is_none()
            && !state.preferences_mode
            && state
                .selected_page_ref()
                .is_some_and(|p| super::utility::enabled(p.module))
        {
            controls.retain(|(_, h)| {
                !matches!(
                    h,
                    Hit::LimitUp
                        | Hit::LimitDown
                        | Hit::LimitAll
                        | Hit::EditPreference(super::Field::Limit)
                        | Hit::Source
                        | Hit::ClearSources
                        | Hit::Route(_)
                        | Hit::Option(_)
                )
            });
            options_view.bottom = options_body.bottom;
            option_rows.clear();
            options_max_scroll = 0.0;
            controls.extend(super::utility::controls(state, options_view));
        }
    }

    if state.editor_tab == 2 && state.creating.is_none() {
        controls.retain(|(_, h)| {
            matches!(
                h,
                Hit::EditorTab(_)
                    | Hit::CardName
                    | Hit::Card(_)
                    | Hit::CardVisible(_)
                    | Hit::CardLock(_)
                    | Hit::CardDelete(_)
                    | Hit::CardLocate(_)
                    | Hit::CardExport(_)
                    | Hit::CardDuplicate(_)
                    | Hit::CardUp(_)
                    | Hit::CardDown(_)
                    | Hit::NewCard
                    | Hit::Import
                    | Hit::ExportAll
                    | Hit::HideAll
                    | Hit::Close
                    | Hit::Save
                    | Hit::SaveKeepOpen
                    | Hit::Cancel
            )
        });
        controls.extend(super::studio::controls(state, right_body));
        page_rows.clear();
        option_rows.clear();
        options_body = super::studio::inspector(state, right_body);
        options_view = options_body;
        options_max_scroll = if options_view.height() > 0.0 {
            (super::studio::content_height(state, right_body) + SCROLL_END_SPACE
                - options_view.height())
            .max(0.0)
        } else {
            0.0
        };
    }

    if !preview_pane.is_empty() {
        controls.extend(super::preview::pane_controls(state, preview_pane));
    }
    if state.creating.is_some() {
        controls.retain(|(_, h)| {
            matches!(
                h,
                Hit::NewCard
                    | Hit::Close
                    | Hit::Import
                    | Hit::ExportAll
                    | Hit::Card(_)
                    | Hit::HideAll
                    | Hit::Cancel
                    | Hit::Save
                    | Hit::SaveKeepOpen
                    | Hit::Module(_)
            )
        });
        page_rows.clear();
        option_rows.clear();
    }
    let paint_controls = controls.clone();

    if state.confirm_delete.is_some() {
        controls.clear();
        let (dialog, cancel, confirm) = confirmation_rects(frame);
        controls.push((confirmation_close_rect(dialog), Hit::CancelDelete));
        controls.push((cancel, Hit::CancelDelete));
        controls.push((confirm, Hit::ConfirmDelete));
    }
    if state.confirm_cancel {
        controls.clear();
        let (dialog, cancel, confirm) = confirmation_rects(frame);
        controls.push((confirmation_close_rect(dialog), Hit::DismissCancel));
        controls.push((cancel, Hit::DismissCancel));
        controls.push((confirm, Hit::ConfirmCancel));
    }

    Layout {
        studio_canvas: super::studio::canvas(state, right_body),
        studio_inspector: super::studio::inspector(state, right_body),
        desktop_mode,
        modal: state.confirm_cancel || state.confirm_delete.is_some(),
        appearance_open,
        toolbar_cards: (0..state.config.cards.len())
            .filter(|i| state.card_toolbar_visible(*i))
            .collect(),
        viewport,
        frame,
        header,
        cards_pane,
        cards_body,
        right_pane,
        right_body,
        preview_pane,
        appearance_body,
        card_name,
        page_name,
        page_tabs,
        modules_body,
        options_body,
        options_view,
        options_footer_top,
        footer,
        controls,
        paint_controls,
        card_rows,
        page_rows,
        module_rows,
        option_rows,
        cards_max_scroll,
        modules_max_scroll,
        options_max_scroll,
        pages_max_scroll,
    }
}

/// 确认弹窗的按钮与输入目标共用这份几何，保证绘制和命中完全一致。
pub(super) fn confirmation_rects(frame: Rect) -> (Rect, Rect, Rect) {
    let width = 432.0_f32.min((frame.width() - 32.0).max(260.0));
    let height = 172.0;
    let r = Rect::from_size(
        ((frame.left + frame.right - width) * 0.5).round(),
        ((frame.top + frame.bottom - height) * 0.5).round(),
        width,
        height,
    );
    let btn_y = r.bottom - 44.0;
    let confirm_w = 116.0_f32.min(((r.width() - 50.0) * 0.5).max(84.0));
    let cancel_w = 108.0_f32.min(((r.width() - 50.0) * 0.5).max(80.0));
    let confirm = Rect::from_size(r.right - 20.0 - confirm_w, btn_y, confirm_w, 34.0);
    let cancel = Rect::from_size(confirm.left - 10.0 - cancel_w, btn_y, cancel_w, 34.0);
    (r, cancel, confirm)
}

pub(super) fn confirmation_close_rect(dialog: Rect) -> Rect {
    Rect::from_size(dialog.right - 42.0, dialog.top + 14.0, 28.0, 28.0)
}

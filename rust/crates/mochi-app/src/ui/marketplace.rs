//! 分页显示的社区目录。布局同时决定绘制、鼠标和键盘操作。
use super::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Rect,
    surfaces::{self, ButtonTone},
    text::{self, Emphasis},
    theme::{self, Palette},
    widgets::TextField,
    workspace_ui,
};
use crate::ui::interaction::{HitList, ScrollState};
use mochi_core::marketplace::{Catalog, Category, Package, PackageStatus};
use mochi_core::official_packs::{InstalledPacks, OfficialPackId};
use mochi_i18n::{message as msg, text as tr};
use std::collections::{BTreeSet, HashMap};

pub const PAGE_SIZE: usize = 12;
pub const QUERY_TEXT_INSET_LEFT: f32 = 32.0;
pub const QUERY_TEXT_INSET_RIGHT: f32 = 32.0;

#[cfg(any(test, debug_assertions))]
pub mod fixtures;
#[cfg(test)]
mod tests;

pub struct State {
    pub catalog: Catalog,
    pub category: Option<Category>,
    pub query: TextField,
    pub query_focused: bool,
    pub now_ms: i64,
    pub page: usize,
    pub selected: Option<usize>,
    pub scroll: f32,
    pub loading: bool,
    pub loaded: bool,
    pub installed: HashMap<String, PackageStatus>,
    pub installing: BTreeSet<String>,
    /// 以一字节位掩码记录内置功能包的安装状态。
    pub official_packs: InstalledPacks,
    pub error: String,
    pub notice: String,
    pub hover: Option<Hit>,
    pub focused: Option<Hit>,
}

impl Default for State {
    fn default() -> Self {
        let mut query = TextField::localized("ui.marketplace.search_placeholder");
        query.style = TextStyle::Label;
        Self {
            catalog: Catalog::default(),
            category: None,
            query,
            query_focused: false,
            now_ms: 0,
            page: 0,
            selected: None,
            scroll: 0.0,
            loading: false,
            loaded: false,
            installed: HashMap::new(),
            installing: BTreeSet::new(),
            official_packs: InstalledPacks::EMPTY,
            error: String::new(),
            notice: String::new(),
            hover: None,
            focused: None,
        }
    }
}

fn package_matches_token(p: &Package, token: &str) -> bool {
    p.title.to_lowercase().contains(token)
        || p.summary.to_lowercase().contains(token)
        || p.description.to_lowercase().contains(token)
        || p.id.to_lowercase().contains(token)
        || p.author.to_lowercase().contains(token)
        || p.kind.to_lowercase().contains(token)
        || p.category.label().to_lowercase().contains(token)
}

fn official_pack_matches_token(pack: OfficialPackId, token: &str) -> bool {
    tr(pack.title_key()).to_lowercase().contains(token)
        || tr(pack.summary_key()).to_lowercase().contains(token)
        || pack.id().contains(token)
        || tr("ui.marketplace.badge.official")
            .to_lowercase()
            .contains(token)
}

impl State {
    pub fn filtered_official_packs(&self) -> Vec<OfficialPackId> {
        let page = self.page.min(self.pages().saturating_sub(1));
        if page != 0 || !matches!(self.category, None | Some(Category::Plugin)) {
            return Vec::new();
        }
        let raw_query = self.query.text().trim().to_lowercase();
        let tokens: Vec<&str> = raw_query.split_whitespace().collect();
        OfficialPackId::AVAILABLE
            .into_iter()
            .filter(|&pack| {
                tokens.is_empty()
                    || official_pack_matches_token(pack, &raw_query)
                    || tokens
                        .iter()
                        .all(|tok| official_pack_matches_token(pack, tok))
            })
            .collect()
    }

    pub fn filtered(&self) -> Vec<usize> {
        let raw_query = self.query.text().trim().to_lowercase();
        let tokens: Vec<&str> = raw_query.split_whitespace().collect();
        self.catalog
            .packages
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                self.category.is_none_or(|c| p.category == c)
                    && (tokens.is_empty()
                        || package_matches_token(p, &raw_query)
                        || tokens.iter().all(|tok| package_matches_token(p, tok)))
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn pages(&self) -> usize {
        self.filtered().len().div_ceil(PAGE_SIZE).max(1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Query,
    ClearQuery,
    Category(Option<Category>),
    Item(usize),
    Install(usize),
    Update(usize),
    OpenInstalled(usize),
    OfficialPackToggle(OfficialPackId),
    Previous,
    Next,
    Refresh,
    Releases,
    Back,
}

#[derive(Default)]
pub struct Layout {
    pub area: Rect,
    pub entries: Vec<(Rect, Hit)>,
    pub content: Rect,
    pub body: Rect,
    pub query_box: Rect,
    pub max_scroll: f32,
    pub official_header_y: Option<f32>,
    pub official_cards: Vec<(OfficialPackId, Rect)>,
    pub community_top: f32,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.entries)
            .last_at_where(x, y, |h| {
                !matches!(h, Hit::Item(_)) || self.body.contains(x, y)
            })
            .map(|(_, h)| *h)
    }

    pub fn rect_of(&self, target: Hit) -> Option<Rect> {
        HitList::new(&self.entries).first_rect(&target)
    }
}

const CARD_HEIGHT: f32 = 228.0;
const CARD_STRIDE: f32 = 244.0;
const OFFICIAL_HEADER_HEIGHT: f32 = 30.0;
const OFFICIAL_CARD_HEIGHT: f32 = 114.0;
const OFFICIAL_CARD_STRIDE: f32 = 126.0;
const OFFICIAL_SECTION_GAP: f32 = 18.0;

fn official_pack_icon(pack: OfficialPackId) -> Icon {
    match pack {
        OfficialPackId::MochiAi => Icon::BOT,
        OfficialPackId::Peers => Icon::USER_ROUND,
        OfficialPackId::Agenda => Icon::CALENDAR,
        OfficialPackId::Pomodoro => Icon::TIMER,
        OfficialPackId::DesktopCards => Icon::LAYOUT_GRID,
        OfficialPackId::Automations => Icon::PLAY,
    }
}

fn official_pack_action_rects(card: Rect, installed: bool) -> (Option<Rect>, Rect) {
    let top = card.bottom - 34.0;
    let bottom = card.bottom - 10.0;
    let right = card.right - 12.0;
    let btn_label = if installed {
        tr("settings.official_packs.uninstall")
    } else {
        tr("settings.official_packs.install")
    };
    let btn_w = (text::measure(btn_label, TextStyle::Caption) + 22.0)
        .max(60.0)
        .min((card.width() - 24.0).max(48.0));
    let btn_r = Rect::new((right - btn_w).max(card.left + 12.0), top, right, bottom);
    let badge_r = if installed {
        let badge_w = (text::measure(
            tr("settings.official_packs.installed_badge"),
            TextStyle::Caption,
        ) + 16.0)
            .max(48.0);
        (btn_r.left - 6.0 - badge_w >= card.left + 12.0).then(|| {
            Rect::new(
                btn_r.left - 6.0 - badge_w,
                top + 1.0,
                btn_r.left - 6.0,
                bottom - 1.0,
            )
        })
    } else {
        None
    };
    (badge_r, btn_r)
}

fn push_clipped_card_action(out: &mut Layout, btn: Rect, hit: Hit) {
    let clipped = btn.intersect(&out.body);
    if clipped.width() >= 12.0 && clipped.height() >= 12.0 {
        out.entries.push((clipped, hit));
    }
}

fn show_community_empty_state(state: &State, has_official_results: bool) -> bool {
    state.filtered().is_empty()
        && (!has_official_results || state.loading || !state.error.is_empty())
}

#[allow(clippy::type_complexity)]
fn card_action_rects(
    card: Rect,
    status: &PackageStatus,
    installing: bool,
) -> (Option<Rect>, Option<(Rect, bool)>, Option<(Rect, bool)>) {
    // Returns: (installed_badge_rect, open_or_primary_btn: (rect, primary), secondary_update_btn: (rect, primary))
    let top = card.bottom - 38.0;
    let bottom = card.bottom - 10.0;
    let right = card.right - 12.0;
    if installing {
        let w = (text::measure(tr("ui.marketplace.installing"), TextStyle::Caption) + 20.0)
            .max(68.0)
            .min((card.width() - 24.0).max(48.0));
        return (Some(Rect::new(right - w, top, right, bottom)), None, None);
    }
    match status {
        PackageStatus::NotInstalled => {
            let w = (text::measure(tr("ui.marketplace.install_now"), TextStyle::Caption) + 22.0)
                .max(76.0)
                .min((card.width() - 24.0).max(56.0));
            (
                None,
                Some((Rect::new(right - w, top, right, bottom), true)),
                None,
            )
        }
        PackageStatus::Installed(_) => {
            let open_w = (text::measure(tr("ui.marketplace.open_installed"), TextStyle::Caption)
                + 20.0)
                .max(52.0);
            let badge_w = (text::measure(tr("ui.marketplace.installed_badge"), TextStyle::Caption)
                + 16.0)
                .max(50.0);
            let open_r = Rect::new((right - open_w).max(card.left + 12.0), top, right, bottom);
            let badge_r = (open_r.left - 6.0 - badge_w >= card.left + 12.0).then(|| {
                Rect::new(
                    open_r.left - 6.0 - badge_w,
                    top + 2.0,
                    open_r.left - 6.0,
                    bottom - 2.0,
                )
            });
            (badge_r, Some((open_r, false)), None)
        }
        PackageStatus::UpdateAvailable { .. } => {
            let upd_w = (text::measure(tr("ui.marketplace.update_now"), TextStyle::Caption) + 20.0)
                .max(52.0);
            let open_w = (text::measure(tr("ui.marketplace.open_installed"), TextStyle::Caption)
                + 18.0)
                .max(48.0);
            let badge_w = (text::measure(tr("ui.marketplace.installed_badge"), TextStyle::Caption)
                + 14.0)
                .max(48.0);
            let upd_r = Rect::new((right - upd_w).max(card.left + 12.0), top, right, bottom);
            let open_right = upd_r.left - 6.0;
            let open_r = (open_right - open_w >= card.left + 12.0).then(|| {
                (
                    Rect::new(open_right - open_w, top, open_right, bottom),
                    false,
                )
            });
            let badge_left_anchor = open_r.map(|(r, _)| r.left).unwrap_or(upd_r.left);
            let badge_r = (badge_left_anchor - 6.0 - badge_w >= card.left + 12.0).then(|| {
                Rect::new(
                    badge_left_anchor - 6.0 - badge_w,
                    top + 2.0,
                    badge_left_anchor - 6.0,
                    bottom - 2.0,
                )
            });
            (badge_r, open_r, Some((upd_r, true)))
        }
    }
}

pub fn layout(state: &State, area: Rect) -> Layout {
    let c = workspace_ui::column(area, f32::MAX);
    let mut out = Layout {
        area,
        content: c,
        ..Default::default()
    };
    let title_w = text::measure(tr("ui.marketplace.title"), TextStyle::Heading2) + 20.0;
    let controls_reserved = 84.0;
    let mut y = c.top + 50.0;

    if let Some(selected_idx) = state.selected {
        out.entries
            .push((Rect::from_size(c.left, y, 32.0, 32.0), Hit::Back));
        y += 44.0;
        out.body = Rect::new(c.left, y, c.right, (c.bottom - 70.0).max(y));
        if let Some(p) = state.catalog.packages.get(selected_idx) {
            out.max_scroll =
                ScrollState::new(detail_height(p, c.width()), out.body.height()).max_offset();
            let key = p.key();
            if !state.installing.contains(&key) {
                let action_y = c.bottom - 62.0;
                match state
                    .installed
                    .get(&key)
                    .unwrap_or(&PackageStatus::NotInstalled)
                {
                    PackageStatus::NotInstalled => {
                        let w = (text::measure(tr("ui.marketplace.install_now"), TextStyle::Label)
                            + 32.0)
                            .max(116.0)
                            .min(c.width().max(48.0));
                        out.entries.push((
                            Rect::from_size(c.left, action_y, w, 36.0),
                            Hit::Install(selected_idx),
                        ));
                    }
                    PackageStatus::Installed(_) => {
                        let badge_w = (text::measure(
                            tr("ui.marketplace.installed_badge"),
                            TextStyle::Caption,
                        ) + 22.0)
                            .max(62.0);
                        let open_x = (c.left + badge_w + 10.0).min(c.right);
                        let open_w =
                            (text::measure(tr("ui.marketplace.open_installed"), TextStyle::Label)
                                + 28.0)
                                .max(84.0)
                                .min((c.right - open_x).max(48.0));
                        if open_x + open_w <= c.right + 0.1 {
                            out.entries.push((
                                Rect::from_size(open_x, action_y, open_w, 36.0),
                                Hit::OpenInstalled(selected_idx),
                            ));
                        }
                    }
                    PackageStatus::UpdateAvailable { latest_version, .. } => {
                        let badge_w = (text::measure(
                            tr("ui.marketplace.installed_badge"),
                            TextStyle::Caption,
                        ) + 20.0)
                            .max(58.0);
                        let mut cursor_x = c.left;
                        if c.width() >= 280.0 {
                            cursor_x += badge_w + 8.0;
                        }
                        let open_w =
                            (text::measure(tr("ui.marketplace.open_installed"), TextStyle::Label)
                                + 24.0)
                                .max(72.0)
                                .min((c.width() * 0.35).max(56.0));
                        if cursor_x + open_w <= c.right {
                            out.entries.push((
                                Rect::from_size(cursor_x, action_y, open_w, 36.0),
                                Hit::OpenInstalled(selected_idx),
                            ));
                            cursor_x += open_w + 8.0;
                        }
                        let upd_label = msg(
                            "ui.marketplace.update_to",
                            &[("version", latest_version.clone())],
                        );
                        let remain = (c.right - cursor_x).max(0.0);
                        if remain >= 64.0 {
                            let upd_w = (text::measure(&upd_label, TextStyle::Label) + 28.0)
                                .max(96.0)
                                .min(remain);
                            out.entries.push((
                                Rect::from_size(cursor_x, action_y, upd_w, 36.0),
                                Hit::Update(selected_idx),
                            ));
                        }
                    }
                }
            }
        }
    } else {
        let inline_search = c.width() >= title_w + controls_reserved + 220.0;
        let search_box = if inline_search {
            let max_w = (c.width() - title_w - controls_reserved - 8.0).min(320.0);
            Rect::from_size(
                c.right - controls_reserved - max_w,
                c.top + 1.0,
                max_w,
                34.0,
            )
        } else {
            let r = Rect::from_size(c.left, c.top + 44.0, c.width(), 34.0);
            y = r.bottom + 12.0;
            r
        };
        out.query_box = search_box;
        if !state.query.text().is_empty() && search_box.width() >= 68.0 {
            let clear_r = Rect::new(
                search_box.right - 30.0,
                search_box.top + 3.0,
                search_box.right - 2.0,
                search_box.bottom - 3.0,
            );
            let query_r = Rect::new(
                search_box.left,
                search_box.top,
                clear_r.left,
                search_box.bottom,
            );
            out.entries.push((query_r, Hit::Query));
            out.entries.push((clear_r, Hit::ClearQuery));
        } else {
            out.entries.push((search_box, Hit::Query));
        }

        let mut x = c.left;
        for category in std::iter::once(None).chain(Category::ALL.into_iter().map(Some)) {
            let label = category
                .map(Category::label)
                .unwrap_or_else(|| tr("ui.marketplace.category.all"));
            let w = (text::measure(label, TextStyle::Label) + 28.0)
                .max(66.0)
                .min(c.width());
            if x > c.left && x + w > c.right {
                x = c.left;
                y += 38.0;
            }
            out.entries
                .push((Rect::from_size(x, y, w, 32.0), Hit::Category(category)));
            x += w + 6.0;
        }
        y += 44.0;
        out.body = Rect::new(c.left, y, c.right, (c.bottom - 62.0).max(y));
        let indices = state.filtered();
        let page = state.page.min(state.pages() - 1);
        let columns = ((c.width() + 16.0) / 246.0).floor().clamp(1.0, 5.0) as usize;
        let width = (c.width() - (columns - 1) as f32 * 16.0) / columns as f32;
        let official_packs = state.filtered_official_packs();
        let official_section_height = if official_packs.is_empty() {
            0.0
        } else {
            OFFICIAL_HEADER_HEIGHT
                + official_packs.len().div_ceil(columns) as f32 * OFFICIAL_CARD_STRIDE
                - 12.0
                + OFFICIAL_SECTION_GAP
        };
        let items: Vec<_> = indices
            .into_iter()
            .skip(page * PAGE_SIZE)
            .take(PAGE_SIZE)
            .collect();
        let show_empty_state = show_community_empty_state(state, !official_packs.is_empty());
        let community_height = if items.is_empty() {
            if show_empty_state {
                196.0
            } else {
                0.0
            }
        } else {
            (items.len().div_ceil(columns) as f32 * CARD_STRIDE - 16.0).max(0.0)
        };
        let total_height = if official_packs.is_empty() {
            if items.is_empty() {
                0.0
            } else {
                community_height
            }
        } else {
            official_section_height + community_height
        };
        out.max_scroll = ScrollState::new(total_height, out.body.height()).max_offset();
        let clamped_scroll = ScrollState::from_max(out.max_scroll).clamp(state.scroll);
        if !official_packs.is_empty() {
            let header_y = y - clamped_scroll;
            out.official_header_y = Some(header_y);
            let cards_y = header_y + OFFICIAL_HEADER_HEIGHT;
            for (position, pack) in official_packs.into_iter().enumerate() {
                let card_rect = Rect::from_size(
                    c.left + (position % columns) as f32 * (width + 16.0),
                    cards_y + (position / columns) as f32 * OFFICIAL_CARD_STRIDE,
                    width,
                    OFFICIAL_CARD_HEIGHT,
                );
                let installed = state.official_packs.is_installed(pack);
                let (_, btn) = official_pack_action_rects(card_rect, installed);
                push_clipped_card_action(&mut out, btn, Hit::OfficialPackToggle(pack));
                out.official_cards.push((pack, card_rect));
            }
        }
        let community_y = y + official_section_height - clamped_scroll;
        out.community_top = community_y;
        for (position, i) in items.into_iter().enumerate() {
            let card_rect = Rect::from_size(
                c.left + (position % columns) as f32 * (width + 16.0),
                community_y + (position / columns) as f32 * CARD_STRIDE,
                width,
                CARD_HEIGHT,
            );
            out.entries.push((card_rect, Hit::Item(i)));
            if let Some(pkg) = state.catalog.packages.get(i) {
                let key = pkg.key();
                let installing = state.installing.contains(&key);
                let status = state
                    .installed
                    .get(&key)
                    .unwrap_or(&PackageStatus::NotInstalled);
                let (_, first_btn, second_btn) = card_action_rects(card_rect, status, installing);
                match status {
                    PackageStatus::NotInstalled if !installing => {
                        if let Some((btn, _)) = first_btn {
                            push_clipped_card_action(&mut out, btn, Hit::Install(i));
                        }
                    }
                    PackageStatus::Installed(_) if !installing => {
                        if let Some((btn, _)) = first_btn {
                            push_clipped_card_action(&mut out, btn, Hit::OpenInstalled(i));
                        }
                    }
                    PackageStatus::UpdateAvailable { .. } if !installing => {
                        if let Some((btn, _)) = first_btn {
                            push_clipped_card_action(&mut out, btn, Hit::OpenInstalled(i));
                        }
                        if let Some((btn, _)) = second_btn {
                            push_clipped_card_action(&mut out, btn, Hit::Update(i));
                        }
                    }
                    _ => {}
                }
            }
        }
        let fy = c.bottom - 54.0;
        if page > 0 {
            out.entries
                .push((Rect::from_size(c.left, fy, 32.0, 32.0), Hit::Previous));
        }
        if page + 1 < state.pages() {
            out.entries
                .push((Rect::from_size(c.right - 32.0, fy, 32.0, 32.0), Hit::Next));
        }
    }

    let controls_y = c.top;
    let has_release = !state.catalog.release.is_empty();
    if !state.loading && state.installing.is_empty() {
        let x = c.right - if has_release { 72.0 } else { 32.0 };
        out.entries
            .push((Rect::from_size(x, controls_y, 32.0, 32.0), Hit::Refresh));
    }
    if has_release {
        out.entries.push((
            Rect::from_size(c.right - 32.0, controls_y, 32.0, 32.0),
            Hit::Releases,
        ));
    }
    out
}

fn description(p: &Package) -> &str {
    if p.description.is_empty() {
        &p.summary
    } else {
        &p.description
    }
}

fn wrap(value: &str, style: TextStyle, width: f32) -> Vec<String> {
    value
        .split('\n')
        .flat_map(|line| {
            if line.is_empty() {
                vec![String::new()]
            } else {
                text::wrap_runs(&[text::Run::plain(line)], style, width.max(1.0))
                    .into_iter()
                    .map(|runs| runs.into_iter().map(|r| r.text).collect())
                    .collect()
            }
        })
        .collect()
}

fn detail_height(p: &Package, width: f32) -> f32 {
    let inner_w = (width - 28.0).max(1.0);
    292.0
        + wrap(&p.title, TextStyle::Heading2, inner_w).len() as f32 * 32.0
        + wrap(description(p), TextStyle::Body, inner_w).len() as f32 * 25.0
}

fn icon(category: Category) -> Icon {
    match category {
        Category::Document | Category::Template => Icon::FILE_TEXT,
        Category::Base => Icon::TABLE,
        Category::Canvas => Icon::IMAGE,
        Category::Workflow => Icon::PLAY,
        Category::Agent => Icon::BOT,
        Category::KnowledgeBase => Icon::BOOK_OPEN,
        Category::Plugin => Icon::BLOCKS,
    }
}

fn cover(list: &mut DrawList, r: Rect, p: &Package, palette: &Palette) {
    let dark = theme::is_dark(palette);
    list.rounded_rect_alpha(
        r,
        7.0,
        if dark { 0x000000 } else { palette.foreground },
        if dark { 0.26 } else { 0.055 },
    );
    list.rounded_border(
        r,
        7.0,
        theme::mix(
            palette.foreground,
            palette.border,
            if dark { 0.12 } else { 0.08 },
        ),
    );
    if let Some(src) = &p.image {
        list.image(r, src, &p.title);
    } else {
        list.icon_centered(r, icon(p.category), 36.0, palette.muted);
    }
}

fn lines(
    list: &mut DrawList,
    x: f32,
    y: &mut f32,
    width: f32,
    value: &str,
    style: TextStyle,
    color: u32,
    height: f32,
    limit: usize,
) {
    let wrapped = wrap(value, style, width);
    for (i, line) in wrapped.iter().take(limit).enumerate() {
        let line = if i + 1 == limit && wrapped.len() > limit {
            text::ellipsize(&format!("{line}…"), style, width)
        } else {
            line.clone()
        };
        list.text(Rect::from_size(x, *y, width, height), line, style, color);
        *y += height;
    }
}

fn paint_badge_pill(list: &mut DrawList, r: Rect, label: &str, accent_tint: bool, p: &Palette) {
    const INSTALLED_GREEN: u32 = 0x16a34a;
    let dark = theme::is_dark(p);
    let tint = if accent_tint {
        p.accent
    } else {
        INSTALLED_GREEN
    };
    list.rounded_rect_alpha(
        r,
        5.0,
        theme::mix(
            tint,
            if dark { p.surface_elevated } else { 0xffffff },
            if dark { 0.22 } else { 0.14 },
        ),
        if dark { 0.88 } else { 0.94 },
    );
    list.rounded_border(r, 5.0, theme::mix(tint, p.border, 0.42));
    list.text_run(
        r,
        text::ellipsize(label, TextStyle::Caption, (r.width() - 10.0).max(0.0)),
        TextStyle::Caption,
        tint,
        Align::Center,
        Emphasis::Bold,
    );
}

fn paint_compact_card_button(
    list: &mut DrawList,
    r: Rect,
    label: &str,
    primary: bool,
    hovered: bool,
    p: &Palette,
) {
    surfaces::button(
        list,
        r,
        None,
        label,
        if primary {
            ButtonTone::SolidAccent
        } else {
            ButtonTone::Secondary
        },
        hovered,
        false,
        p,
    );
}

fn paint_category_tracks(list: &mut DrawList, entries: &[(Rect, Hit)], p: &Palette) {
    let mut row: Option<Rect> = None;
    for (r, h) in entries {
        if !matches!(h, Hit::Category(_)) {
            continue;
        }
        if let Some(cur) = row {
            if (r.top - cur.top).abs() < 2.0 {
                row = Some(Rect::new(
                    cur.left.min(r.left),
                    cur.top.min(r.top),
                    cur.right.max(r.right),
                    cur.bottom.max(r.bottom),
                ));
                continue;
            }
            surfaces::segmented_track(
                list,
                Rect::new(
                    cur.left - 2.0,
                    cur.top - 2.0,
                    cur.right + 2.0,
                    cur.bottom + 2.0,
                ),
                p,
            );
        }
        row = Some(*r);
    }
    if let Some(cur) = row {
        surfaces::segmented_track(
            list,
            Rect::new(
                cur.left - 2.0,
                cur.top - 2.0,
                cur.right + 2.0,
                cur.bottom + 2.0,
            ),
            p,
        );
    }
}

pub fn paint(list: &mut DrawList, state: &State, lay: &Layout, p: &Palette) {
    let root_area = if !lay.area.is_empty() {
        lay.area
    } else {
        lay.body
    };
    if !root_area.is_empty() {
        list.surface(root_area, p.area_main_default);
    }
    let p = &surfaces::material_palette(p);
    let c = lay.content;
    let outer_clip = if !lay.area.is_empty() { lay.area } else { c };
    list.push_clip(outer_clip);
    let title_right = if !lay.query_box.is_empty() && lay.query_box.top < c.top + 36.0 {
        (lay.query_box.left - 12.0).max(c.left + 1.0)
    } else {
        (c.right - 84.0).max(c.left + 1.0)
    };
    list.text(
        Rect::new(c.left, c.top, title_right, c.top + 36.0),
        tr("ui.marketplace.title"),
        TextStyle::Heading2,
        p.foreground,
    );

    if !lay.query_box.is_empty() {
        let query_hovered = matches!(state.hover, Some(Hit::Query | Hit::ClearQuery))
            || matches!(state.focused, Some(Hit::Query | Hit::ClearQuery));
        surfaces::input_well(list, lay.query_box, state.query_focused, query_hovered, p);
        list.icon_centered(
            Rect::new(
                lay.query_box.left + 9.0,
                lay.query_box.top,
                lay.query_box.left + 27.0,
                lay.query_box.bottom,
            ),
            Icon::SEARCH,
            15.0,
            if state.query_focused {
                p.accent
            } else {
                p.muted
            },
        );
        let text_right = if state.query.text().is_empty() {
            lay.query_box.right - 10.0
        } else {
            lay.query_box.right - QUERY_TEXT_INSET_RIGHT
        };
        if text_right > lay.query_box.left + QUERY_TEXT_INSET_LEFT {
            let mut query = state.query.clone();
            query.paint(
                list,
                Rect::new(
                    lay.query_box.left + QUERY_TEXT_INSET_LEFT,
                    lay.query_box.top + 4.0,
                    text_right,
                    lay.query_box.bottom - 4.0,
                ),
                state.query_focused,
                p,
                surfaces::bare_field_look(0.0, 0.0, None),
            );
        }
    }

    paint_category_tracks(list, &lay.entries, p);
    for (r, h) in &lay.entries {
        let hover = state.hover == Some(*h) || state.focused == Some(*h);
        let focused = state.focused == Some(*h);
        match h {
            Hit::Query => {}
            Hit::ClearQuery => {
                if hover {
                    list.rounded_rect_alpha(
                        *r,
                        5.0,
                        p.foreground,
                        if theme::is_dark(p) { 0.09 } else { 0.055 },
                    );
                }
                list.icon_centered(*r, Icon::X, 14.0, p.muted);
            }
            Hit::Category(category) => surfaces::segmented_tab(
                list,
                *r,
                category
                    .map(Category::label)
                    .unwrap_or_else(|| tr("ui.marketplace.category.all")),
                state.category == *category,
                hover,
                p,
            ),
            Hit::Item(_) | Hit::OfficialPackToggle(_) => {}
            Hit::Install(_) | Hit::Update(_) | Hit::OpenInstalled(_)
                if state.selected.is_none() =>
            {
                // Grid card buttons are painted inside the clipped body pass below.
            }
            Hit::Install(_) => {
                surfaces::page_button(
                    list,
                    *r,
                    Some(Icon::DOWNLOAD),
                    tr("ui.marketplace.install_now"),
                    ButtonTone::SolidAccent,
                    hover,
                    focused,
                    p,
                );
            }
            Hit::OpenInstalled(_) => {
                surfaces::page_button(
                    list,
                    *r,
                    None,
                    tr("ui.marketplace.open_installed"),
                    ButtonTone::Secondary,
                    hover,
                    focused,
                    p,
                );
            }
            Hit::Update(idx) => {
                let label = state
                    .catalog
                    .packages
                    .get(*idx)
                    .and_then(|pkg| match state.installed.get(&pkg.key()) {
                        Some(PackageStatus::UpdateAvailable { latest_version, .. }) => Some(msg(
                            "ui.marketplace.update_to",
                            &[("version", latest_version.clone())],
                        )),
                        _ => None,
                    })
                    .unwrap_or_else(|| tr("ui.marketplace.update_now").into());
                surfaces::page_button(
                    list,
                    *r,
                    None,
                    &label,
                    ButtonTone::SolidAccent,
                    hover,
                    focused,
                    p,
                );
            }
            _ => {
                let icon = match h {
                    Hit::Previous | Hit::Back => Some(Icon::CHEVRON_LEFT),
                    Hit::Next => Some(Icon::CHEVRON_RIGHT),
                    Hit::Refresh => Some(Icon::ROTATE_CCW),
                    Hit::Releases => Some(Icon::EXTERNAL_LINK),
                    _ => None,
                };
                if let Some(icon) = icon {
                    surfaces::page_button(
                        list,
                        *r,
                        Some(icon),
                        "",
                        ButtonTone::Secondary,
                        hover,
                        focused,
                        p,
                    );
                }
            }
        }
    }

    if let Some(selected_idx) = state.selected {
        if let Some(pkg) = state.catalog.packages.get(selected_idx) {
            let key = pkg.key();
            let action_y = c.bottom - 62.0;
            if state.installing.contains(&key) {
                let w = (text::measure(tr("ui.marketplace.installing"), TextStyle::Label) + 28.0)
                    .max(112.0)
                    .min(c.width().max(48.0));
                paint_badge_pill(
                    list,
                    Rect::from_size(c.left, action_y, w, 36.0),
                    tr("ui.marketplace.installing"),
                    true,
                    p,
                );
            } else {
                match state
                    .installed
                    .get(&key)
                    .unwrap_or(&PackageStatus::NotInstalled)
                {
                    PackageStatus::Installed(_) => {
                        let badge_w = (text::measure(
                            tr("ui.marketplace.installed_badge"),
                            TextStyle::Caption,
                        ) + 22.0)
                            .max(62.0)
                            .min(c.width().max(48.0));
                        paint_badge_pill(
                            list,
                            Rect::from_size(c.left, action_y + 4.0, badge_w, 28.0),
                            tr("ui.marketplace.installed_badge"),
                            false,
                            p,
                        );
                    }
                    PackageStatus::UpdateAvailable { .. } if c.width() >= 280.0 => {
                        let badge_w = (text::measure(
                            tr("ui.marketplace.installed_badge"),
                            TextStyle::Caption,
                        ) + 20.0)
                            .max(58.0);
                        paint_badge_pill(
                            list,
                            Rect::from_size(c.left, action_y + 4.0, badge_w, 28.0),
                            tr("ui.marketplace.installed_badge"),
                            false,
                            p,
                        );
                    }
                    _ => {}
                }
            }
        }
    }

    if state.selected.is_some() && !lay.body.is_empty() {
        surfaces::section_card(list, lay.body, None, 0.0, p);
    }
    let body_clip = if state.selected.is_some() {
        lay.body
    } else {
        Rect::new(
            (lay.body.left - 4.0).max(outer_clip.left),
            (lay.body.top - 2.0).max(outer_clip.top),
            (lay.body.right + 4.0).min(outer_clip.right),
            (lay.body.bottom + 2.0).min(outer_clip.bottom),
        )
    };
    list.push_clip(body_clip);
    if let Some(package) = state.selected.and_then(|i| state.catalog.packages.get(i)) {
        let dx = c.left + 14.0;
        let dw = (c.width() - 28.0).max(1.0);
        let mut y = lay.body.top + 14.0 - ScrollState::from_max(lay.max_scroll).clamp(state.scroll);
        cover(list, Rect::from_size(dx, y, dw, 180.0), package, p);
        y += 198.0;
        lines(
            list,
            dx,
            &mut y,
            dw,
            &package.title,
            TextStyle::Heading2,
            p.foreground,
            32.0,
            usize::MAX,
        );
        let meta = format!(
            "{} · {} · v{}{}",
            if package.official {
                tr("ui.marketplace.badge.official")
            } else {
                tr("ui.marketplace.badge.community")
            },
            package.category.label(),
            package.version,
            if package.author.is_empty() {
                String::new()
            } else {
                format!(" · {}", package.author)
            }
        );
        list.text(
            Rect::from_size(dx, y, dw, 24.0),
            text::ellipsize(&meta, TextStyle::Caption, dw),
            TextStyle::Caption,
            p.muted,
        );
        y += 40.0;
        lines(
            list,
            dx,
            &mut y,
            dw,
            description(package),
            TextStyle::Body,
            p.foreground,
            25.0,
            usize::MAX,
        );
    } else {
        if let Some(header_y) = lay.official_header_y {
            if header_y + OFFICIAL_HEADER_HEIGHT >= lay.body.top && header_y <= lay.body.bottom {
                list.text(
                    Rect::from_size(c.left, header_y + 2.0, c.width(), 22.0),
                    tr("settings.official_packs.section_title"),
                    TextStyle::Label,
                    p.muted,
                );
            }
            for &(pack, r) in &lay.official_cards {
                if r.bottom < lay.body.top || r.top > lay.body.bottom {
                    continue;
                }
                let installed = state.official_packs.is_installed(pack);
                let toggle_hit = Hit::OfficialPackToggle(pack);
                let hovered = state.hover == Some(toggle_hit) || state.focused == Some(toggle_hit);
                surfaces::card_box(list, r, surfaces::SECTION_RADIUS, false, false, p);
                let icon_box = Rect::from_size(r.left + 12.0, r.top + 12.0, 28.0, 28.0);
                list.rounded_rect_alpha(
                    icon_box,
                    7.0,
                    p.accent,
                    if theme::is_dark(p) { 0.16 } else { 0.10 },
                );
                list.icon_centered(icon_box, official_pack_icon(pack), 15.0, p.accent);
                let title_x = icon_box.right + 10.0;
                let title_w = (r.right - 12.0 - title_x).max(1.0);
                list.text(
                    Rect::from_size(title_x, r.top + 14.0, title_w, 22.0),
                    text::ellipsize(tr(pack.title_key()), TextStyle::Label, title_w),
                    TextStyle::Label,
                    p.foreground,
                );
                let mut sy = r.top + 46.0;
                lines(
                    list,
                    r.left + 12.0,
                    &mut sy,
                    (r.width() - 24.0).max(1.0),
                    tr(pack.summary_key()),
                    TextStyle::Caption,
                    p.muted,
                    16.0,
                    2,
                );
                let (badge_r, btn_r) = official_pack_action_rects(r, installed);
                let left_bound = badge_r.map(|b| b.left).unwrap_or(btn_r.left);
                let tag_w = (left_bound - 8.0 - (r.left + 12.0)).max(0.0);
                if tag_w >= 24.0 {
                    list.text(
                        Rect::from_size(r.left + 12.0, r.bottom - 30.0, tag_w, 18.0),
                        text::ellipsize(
                            tr("ui.marketplace.badge.official"),
                            TextStyle::Caption,
                            tag_w,
                        ),
                        TextStyle::Caption,
                        p.muted,
                    );
                }
                if let Some(br) = badge_r {
                    paint_badge_pill(
                        list,
                        br,
                        tr("settings.official_packs.installed_badge"),
                        false,
                        p,
                    );
                }
                paint_compact_card_button(
                    list,
                    btn_r,
                    if installed {
                        tr("settings.official_packs.uninstall")
                    } else {
                        tr("settings.official_packs.install")
                    },
                    !installed,
                    hovered,
                    p,
                );
            }
        }
        for (r, h) in &lay.entries {
            let Hit::Item(i) = h else {
                continue;
            };
            if r.intersect(&lay.body).is_empty() {
                continue;
            }
            let package = &state.catalog.packages[*i];
            let hovered = state.hover == Some(*h);
            let focused = state.focused == Some(*h);
            surfaces::card_box(list, *r, 9.0, hovered, focused, p);
            cover(
                list,
                Rect::new(r.left + 10.0, r.top + 10.0, r.right - 10.0, r.top + 78.0),
                package,
                p,
            );
            let x = r.left + 14.0;
            let width = r.width() - 28.0;
            let title_height = TextStyle::Large.line_height().max(28.0);
            let title_extra = title_height - 28.0;
            list.text(
                Rect::from_size(x, r.top + 88.0, width, title_height),
                text::ellipsize(&package.title, TextStyle::Large, width),
                TextStyle::Large,
                p.foreground,
            );
            let mut y = r.top + 118.0 + title_extra;
            lines(
                list,
                x,
                &mut y,
                width,
                &package.summary,
                TextStyle::Caption,
                p.muted,
                20.0,
                2,
            );

            let key = package.key();
            let installing = state.installing.contains(&key);
            let status = state
                .installed
                .get(&key)
                .unwrap_or(&PackageStatus::NotInstalled);
            let (badge_r, first_btn, second_btn) = card_action_rects(*r, status, installing);
            let left_bound = badge_r
                .map(|b| b.left)
                .or_else(|| first_btn.map(|(b, _)| b.left))
                .or_else(|| second_btn.map(|(b, _)| b.left))
                .unwrap_or(r.right - 14.0);
            let meta_w = (left_bound - 8.0 - x).max(0.0);
            if meta_w >= 24.0 {
                let meta_text = format!(
                    "{} · {}",
                    if package.official {
                        tr("ui.marketplace.badge.official")
                    } else {
                        tr("ui.marketplace.badge.community")
                    },
                    package.category.label()
                );
                list.text(
                    Rect::from_size(x, r.bottom - 34.0, meta_w, 20.0),
                    text::ellipsize(&meta_text, TextStyle::Caption, meta_w),
                    TextStyle::Caption,
                    p.muted,
                );
            }
            if installing {
                if let Some(br) = badge_r {
                    paint_badge_pill(list, br, tr("ui.marketplace.installing"), true, p);
                }
            } else {
                if let Some(br) = badge_r {
                    paint_badge_pill(list, br, tr("ui.marketplace.installed_badge"), false, p);
                }
                match status {
                    PackageStatus::NotInstalled => {
                        if let Some((btn, primary)) = first_btn {
                            let hov = state.hover == Some(Hit::Install(*i))
                                || state.focused == Some(Hit::Install(*i));
                            paint_compact_card_button(
                                list,
                                btn,
                                tr("ui.marketplace.install_now"),
                                primary,
                                hov,
                                p,
                            );
                        }
                    }
                    PackageStatus::Installed(_) => {
                        if let Some((btn, primary)) = first_btn {
                            let hov = state.hover == Some(Hit::OpenInstalled(*i))
                                || state.focused == Some(Hit::OpenInstalled(*i));
                            paint_compact_card_button(
                                list,
                                btn,
                                tr("ui.marketplace.open_installed"),
                                primary,
                                hov,
                                p,
                            );
                        }
                    }
                    PackageStatus::UpdateAvailable { .. } => {
                        if let Some((btn, primary)) = first_btn {
                            let hov = state.hover == Some(Hit::OpenInstalled(*i))
                                || state.focused == Some(Hit::OpenInstalled(*i));
                            paint_compact_card_button(
                                list,
                                btn,
                                tr("ui.marketplace.open_installed"),
                                primary,
                                hov,
                                p,
                            );
                        }
                        if let Some((btn, primary)) = second_btn {
                            let hov = state.hover == Some(Hit::Update(*i))
                                || state.focused == Some(Hit::Update(*i));
                            paint_compact_card_button(
                                list,
                                btn,
                                tr("ui.marketplace.update_now"),
                                primary,
                                hov,
                                p,
                            );
                        }
                    }
                }
            }
        }
        if show_community_empty_state(state, !lay.official_cards.is_empty()) {
            let empty_y = lay.community_top + 8.0;
            let empty_h = 188.0_f32.min(lay.body.height().max(120.0));
            surfaces::card_box(
                list,
                Rect::from_size(c.left, empty_y, c.width(), empty_h),
                surfaces::SECTION_RADIUS,
                false,
                false,
                p,
            );
            let has_query = !state.query.text().trim().is_empty();
            let (title, detail) = if state.loading {
                (
                    tr("ui.marketplace.empty.loading_title"),
                    tr("ui.marketplace.empty.loading_detail"),
                )
            } else if !state.error.is_empty() {
                (
                    tr("ui.marketplace.empty.error_title"),
                    tr("ui.marketplace.empty.error_detail"),
                )
            } else if has_query {
                (tr("ui.marketplace.search_empty"), "")
            } else if state.category == Some(Category::Plugin) {
                (
                    tr("ui.marketplace.empty.plugins_title"),
                    tr("ui.marketplace.empty.plugins_detail"),
                )
            } else {
                (
                    tr("ui.marketplace.empty.no_items_title"),
                    tr("ui.marketplace.empty.no_items_detail"),
                )
            };
            list.icon_centered(
                Rect::from_size(c.left, empty_y + 20.0, c.width(), 64.0),
                if has_query {
                    Icon::SEARCH
                } else {
                    Icon::BLOCKS
                },
                36.0,
                p.muted,
            );
            list.text_aligned(
                Rect::from_size(
                    c.left,
                    empty_y + 98.0,
                    c.width(),
                    TextStyle::Large.line_height().max(28.0),
                ),
                title,
                TextStyle::Large,
                p.foreground,
                Align::Center,
            );
            if !detail.is_empty() {
                list.text_aligned(
                    Rect::from_size(c.left, empty_y + 139.0, c.width(), 24.0),
                    text::ellipsize(detail, TextStyle::Caption, (c.width() - 24.0).max(1.0)),
                    TextStyle::Caption,
                    p.muted,
                    Align::Center,
                );
            }
        }
    }
    list.pop_clip();
    if lay.max_scroll > 0.0 && lay.body.height() > 0.0 {
        let height = (lay.body.height() * lay.body.height() / (lay.body.height() + lay.max_scroll))
            .max(24.0)
            .min(lay.body.height());
        let top = lay.body.top
            + (lay.body.height() - height)
                * ScrollState::from_max(lay.max_scroll).clamp(state.scroll)
                / lay.max_scroll;
        list.rounded_rect(
            Rect::from_size(c.right - 3.0, top, 3.0, height),
            1.5,
            p.muted,
        );
    }
    if state.selected.is_none() {
        list.text_aligned(
            Rect::new(
                c.left + 90.0,
                c.bottom - 54.0,
                c.right - 90.0,
                c.bottom - 22.0,
            ),
            format!(
                "{} / {}",
                state.page.min(state.pages() - 1) + 1,
                state.pages()
            ),
            TextStyle::Label,
            p.muted,
            Align::Center,
        );
    }
    let message = if !state.error.is_empty() {
        state.error.clone()
    } else if !state.installing.is_empty() {
        tr("ui.marketplace.installing").into()
    } else if state.loading {
        tr("ui.marketplace.status.refreshing").into()
    } else if !state.notice.is_empty() {
        state.notice.clone()
    } else if let Some(item) = state.selected.and_then(|i| state.catalog.packages.get(i)) {
        format!("{} · {:.1} MB", item.asset, item.size as f64 / 1048576.0)
    } else if state.catalog.release.is_empty() {
        msg(
            "ui.marketplace.status.package_count",
            &[("count", state.filtered().len().to_string())],
        )
    } else {
        msg(
            "ui.marketplace.status.package_count_release",
            &[
                ("count", state.filtered().len().to_string()),
                ("release", state.catalog.release.clone()),
            ],
        )
    };
    list.text(
        Rect::from_size(c.left, c.bottom - 20.0, c.width(), 20.0),
        text::ellipsize(&message, TextStyle::Caption, c.width()),
        TextStyle::Caption,
        if state.error.is_empty() {
            p.muted
        } else {
            p.danger
        },
    );
    list.pop_clip();
    if let Some((rect, hit)) = lay
        .entries
        .iter()
        .find(|(_, h)| Some(*h) == state.hover.or(state.focused))
    {
        let label = match hit {
            Hit::Refresh => tr("ui.marketplace.action.refresh"),
            Hit::Releases => tr("ui.marketplace.action.releases"),
            Hit::Previous => tr("ui.marketplace.action.previous"),
            Hit::Next => tr("ui.marketplace.action.next"),
            Hit::Back => tr("ui.marketplace.action.back"),
            _ => "",
        };
        if !label.is_empty() {
            let y = if rect.bottom + 34.0 > c.bottom {
                rect.top - 32.0
            } else {
                rect.bottom + 5.0
            };
            let tip = Rect::from_size(
                (rect.right - 76.0).max(c.left).min(c.right - 76.0),
                y,
                76.0,
                26.0,
            );
            surfaces::solid_card(list, tip, 5.0, p);
            list.text_aligned(tip, label, TextStyle::Caption, p.foreground, Align::Center);
        }
    }
}

//! 主窗口右侧栏的“卡片”面板：选一张卡片，用与桌面完全相同的绘制和交互来使用它。
//!
//! 墨池窗口铺满屏幕时桌面卡片被挡住；侧栏让同一张卡片在写作时也触手可及。
//! 显示的卡片：桌面上显示中的，以及外观里勾选了“侧栏显示”的（可以只在侧栏使用）。
use super::*;
use crate::ui::{
    draw::{Align, TextStyle},
    icons::Icon,
    layout::Edges,
    text,
};

const PADDING: f32 = 12.0;
const PILL_HEIGHT: f32 = 28.0;

#[derive(Debug, Default, Clone)]
pub(in crate::app) struct Layout {
    pills: Vec<(Rect, String)>,
    manage: Rect,
    /// 卡片内容区域（不含外框内边距）。
    card: Rect,
    empty_action: Option<Rect>,
}

impl App {
    fn desktop_sidebar_cards(&self) -> Vec<model::Card> {
        self.desktop_effective_cards()
            .into_iter()
            .filter(|c| c.enabled || c.appearance.sidebar)
            .collect()
    }

    /// 侧栏用的卡片外观：沿用卡片自己的字号和配色，背景与置顶类设置交给主窗口主题。
    fn desktop_sidebar_spec(
        &self,
        card: &model::Card,
        rect: Rect,
    ) -> Option<(desktop_window::Spec, desktop_window::View)> {
        let live = self.desktop_widget_live();
        let (mut spec, view) = self.desktop_card_view(card, &live)?;
        spec.embedded = true;
        spec.width = rect.width().max(1.0) as u32;
        spec.height = rect.height().max(1.0) as u32;
        spec.appearance.capsule = false;
        spec.appearance.edge_dock = false;
        spec.appearance.background_color = None;
        spec.appearance.font_color = None;
        spec.appearance.opacity = 100;
        // 侧栏较窄，字号不超过 16，避免一行只放得下几个字。
        spec.appearance.font_size = spec.appearance.font_size.min(16);
        Some((spec, view))
    }

    fn desktop_sidebar_selected(&mut self) -> Option<model::Card> {
        let cards = self.desktop_sidebar_cards();
        let current = self.desktop.sidebar.card.clone();
        let chosen = cards
            .iter()
            .find(|c| Some(&c.id) == current.as_ref())
            .or_else(|| cards.first())
            .cloned();
        self.desktop
            .sidebar
            .select(chosen.as_ref().map(|c| c.id.clone()));
        chosen
    }

    pub(in crate::app) fn paint_cards_sidebar(&mut self, body: Rect, p: &Palette) {
        let mut layout = Layout::default();
        let inner = body.inset(Edges::xy(PADDING, PADDING));
        let title_rect = Rect::new(inner.left, inner.top, inner.right - 32.0, inner.top + 28.0);
        self.list.text(
            title_rect,
            mochi_i18n::text("app.desktop_cards.sidebar.title"),
            TextStyle::Title,
            p.foreground,
        );
        layout.manage = Rect::from_size(inner.right - 28.0, inner.top, 28.0, 28.0);
        self.list
            .icon_centered(layout.manage, Icon::SLIDERS_HORIZONTAL, 15.0, p.muted);

        let cards = self.desktop_sidebar_cards();
        let selected = self.desktop_sidebar_selected();
        let mut y = inner.top + 36.0;
        if cards.is_empty() || !self.desktop.loaded {
            let message = if self.desktop.loaded {
                mochi_i18n::text("app.desktop_cards.sidebar.empty")
            } else {
                mochi_i18n::text("app.desktop.reading_page")
            };
            for line in wrap_lines(message, inner.width()) {
                self.list.text(
                    Rect::new(inner.left, y, inner.right, y + 21.0),
                    line,
                    TextStyle::Caption,
                    p.muted,
                );
                y += 21.0;
            }
            if self.desktop.loaded {
                let label = mochi_i18n::text("app.desktop_cards.sidebar.manage");
                let w = text::measure(label, TextStyle::Caption) + 28.0;
                let button = Rect::from_size(inner.left, y + 12.0, w, 30.0);
                self.list.rounded_border(button, 8.0, p.border);
                self.list.text_aligned(
                    button,
                    label,
                    TextStyle::Caption,
                    p.foreground,
                    Align::Center,
                );
                layout.empty_action = Some(button);
            }
            self.desktop.sidebar_layout = layout;
            return;
        }

        // 卡片选择：按名称排成药丸，放不下时换行，最多两行。
        let mut x = inner.left;
        let mut rows = 1;
        for card in &cards {
            let w = (text::measure(&card.title, TextStyle::Caption) + 24.0).min(inner.width());
            if x > inner.left && x + w > inner.right {
                if rows == 2 {
                    break;
                }
                rows += 1;
                x = inner.left;
                y += PILL_HEIGHT + 6.0;
            }
            let r = Rect::from_size(x, y, w, PILL_HEIGHT);
            let active = selected.as_ref().is_some_and(|c| c.id == card.id);
            if active {
                self.list.rounded_rect(
                    r,
                    PILL_HEIGHT / 2.0,
                    p.selection_background_on(p.area_assistant_default),
                );
            } else {
                self.list.rounded_border(r, PILL_HEIGHT / 2.0, p.border);
            }
            self.list.text_aligned(
                r,
                text::ellipsize(&card.title, TextStyle::Caption, w - 16.0),
                TextStyle::Caption,
                if active { p.foreground } else { p.muted },
                Align::Center,
            );
            layout.pills.push((r, card.id.clone()));
            x += w + 6.0;
        }
        y += PILL_HEIGHT + 10.0;

        let frame = Rect::new(inner.left, y, inner.right, inner.bottom);
        if frame.height() < 80.0 {
            self.desktop.sidebar_layout = layout;
            return;
        }
        self.list.rounded_surface(frame, 12.0, p.surface);
        self.list.rounded_border(frame, 12.0, p.border);
        let card_rect = frame.inset(Edges::xy(2.0, 2.0));
        layout.card = card_rect;
        if let Some(card) = selected {
            if let Some((spec, view)) = self.desktop_sidebar_spec(&card, card_rect) {
                self.desktop
                    .sidebar
                    .paint(&mut self.list, &spec, &view, card_rect);
            }
        }
        self.desktop.sidebar_layout = layout;
    }

    pub(in crate::app) fn on_cards_sidebar_click(&mut self, x: f32, y: f32) {
        let layout = self.desktop.sidebar_layout.clone();
        {
            if layout.manage.contains(x, y) || layout.empty_action.is_some_and(|r| r.contains(x, y))
            {
                self.open_desktop_manager();
                return;
            }
            if let Some((_, id)) = layout.pills.iter().find(|(r, _)| r.contains(x, y)) {
                self.desktop.sidebar.select(Some(id.clone()));
                self.invalidate_main();
                return;
            }
            if !layout.card.contains(x, y) {
                return;
            }
            let Some(card) = self.desktop_sidebar_selected() else {
                return;
            };
            let Some((spec, view)) = self.desktop_sidebar_spec(&card, layout.card) else {
                return;
            };
            if let Some(kind) = self.desktop.sidebar.click(&spec, &view, layout.card, x, y) {
                self.desktop_dispatch(desktop_window::Event {
                    card: card.id.clone(),
                    kind,
                });
            }
            self.invalidate_main();
        }
    }

    /// 侧栏里卡片的悬停；返回是否需要重画。
    pub(in crate::app) fn desktop_sidebar_pointer(&mut self, x: f32, y: f32) -> bool {
        if self.state.right_panel != RightPanel::Cards || !self.state.right_sidebar_visible() {
            return false;
        }
        let rect = self.desktop.sidebar_layout.card;
        if !rect.contains(x, y) {
            return self.desktop.sidebar.clear_hover();
        }
        let Some(card) = self.desktop_sidebar_selected() else {
            return false;
        };
        match self.desktop_sidebar_spec(&card, rect) {
            Some((spec, view)) => self.desktop.sidebar.pointer(&spec, &view, rect, x, y),
            None => false,
        }
    }

    pub(in crate::app) fn desktop_sidebar_wheel(&mut self, x: f32, y: f32, step: f32) -> bool {
        let rect = self.desktop.sidebar_layout.card;
        if !rect.contains(x, y) {
            return false;
        }
        let Some(card) = self.desktop_sidebar_selected() else {
            return false;
        };
        let Some((spec, view)) = self.desktop_sidebar_spec(&card, rect) else {
            return false;
        };
        self.desktop.sidebar.scroll(&spec, &view, rect, step);
        true
    }
}

fn wrap_lines(message: &str, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for ch in message.chars() {
        let candidate = format!("{line}{ch}");
        if !line.is_empty() && text::measure(&candidate, TextStyle::Caption) > width {
            lines.push(std::mem::take(&mut line));
        }
        line.push(ch);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

impl App {
    /// 右侧栏截图夹具：一张自定义面板（数据组件）和一张日程卡片，都只在侧栏显示。
    /// 快照同步构建，读取的是夹具工作区里真实的日程数据。
    pub(in crate::app) fn desktop_prepare_sidebar_fixture(
        &mut self,
        root: &std::path::Path,
        show_agenda: bool,
    ) -> anyhow::Result<usize> {
        use model::studio::{DataBinding, Display, Kind, Node};
        let data = |title: &str, module: &str, display: Display, y: u16, h: u16| {
            let mut n = Node::new(Kind::Data);
            n.title = title.into();
            n.target = module.into();
            n.font_size = 14;
            n.x = 0;
            n.y = y;
            n.width = 10000;
            n.height = h;
            n.data = Some(DataBinding {
                module: module.into(),
                display,
                ..Default::default()
            });
            n
        };
        let mut clock = Node::new(Kind::Clock);
        clock.target = "%H:%M".into();
        clock.font_size = 40;
        clock.x = 0;
        clock.y = 0;
        clock.width = 10000;
        clock.height = 1500;
        let mut dash = model::Card::new("今日面板", Module::Custom);
        dash.enabled = false;
        dash.appearance.sidebar = true;
        dash.pages[0].title = "今日".into();
        dash.pages[0].studio.nodes = vec![
            clock,
            data("今日进度", "schedule", Display::Progress, 1700, 2000),
            data("下一件事", "schedule", Display::Spotlight, 3900, 1900),
            data("日程", "schedule", Display::List, 6000, 4000),
        ];
        let mut agenda = model::Card::new("日程待办", Module::Schedule);
        agenda.enabled = false;
        agenda.appearance.sidebar = true;
        let config = DesktopConfig {
            cards: vec![dash, agenda.clone()],
            ..Default::default()
        };
        self.desktop.snapshot = model::SnapshotBuilder::new(root).build(&config)?;
        self.desktop.root = Some(root.to_path_buf());
        self.desktop.config = config;
        self.desktop.loaded = true;
        self.desktop.sidebar.select(None);
        if show_agenda {
            self.desktop.sidebar.select(Some(agenda.id));
        }
        self.state.right_panel = RightPanel::Cards;
        self.paint(HWND::default())?;
        Ok(self.desktop.sidebar_layout.pills.len())
    }
}

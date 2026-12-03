//! 首次启动欢迎页（Onboarding & Workspace）：居中品牌卡片、主次入口、历史工作区与 30 秒快速引导。

use super::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Rect,
    text,
    theme::Palette,
};
use crate::ui::interaction::HitList;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WelcomeHit {
    NewWorkspace,
    OpenFolder,
    OpenSample,
    RecentWorkspace(usize),
    ThemeLight,
    ThemeDark,
    RefreshAgents,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentWorkspaceItem {
    pub name: String,
    pub path_display: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedAgent {
    pub id: &'static str,
    pub label: &'static str,
    pub installed: bool,
}

pub struct WelcomeModel<'a> {
    pub recent: &'a [RecentWorkspaceItem],
    pub agents: &'a [DetectedAgent],
    pub dark: bool,
    pub hover: Option<WelcomeHit>,
}

#[derive(Debug, Default, Clone)]
pub struct WelcomeLayout {
    pub card: Rect,
    pub hits: Vec<(Rect, WelcomeHit)>,
}

impl WelcomeLayout {
    pub fn hit(&self, x: f32, y: f32) -> Option<WelcomeHit> {
        HitList::new(&self.hits).last_at(x, y).map(|(_, hit)| *hit)
    }
}

pub fn paint(
    list: &mut DrawList,
    area: Rect,
    model: &WelcomeModel<'_>,
    p: &Palette,
) -> WelcomeLayout {
    let mut layout = WelcomeLayout::default();
    if area.is_empty() {
        return layout;
    }

    let card_w = 640.0_f32.min((area.width() - 40.0).max(320.0));
    let recent_rows = model.recent.len().min(4);
    let recent_section_h = if recent_rows == 0 {
        56.0
    } else {
        28.0 + recent_rows as f32 * 44.0
    };
    let card_h = (238.0 + recent_section_h + 114.0).min((area.height() - 32.0).max(380.0));
    let card = Rect::from_size(
        (area.left + area.right - card_w) / 2.0,
        (area.top + area.bottom - card_h) / 2.0,
        card_w,
        card_h,
    );
    layout.card = card;

    list.rounded_rect(card, 14.0, p.surface);
    list.rounded_border(card, 14.0, p.border);

    let pad = 28.0_f32;
    let inner_x = card.left + pad;
    let inner_w = card.width() - pad * 2.0;
    let mut y = card.top + pad;

    // 品牌标识与欢迎语
    let badge = Rect::from_size(inner_x, y, 40.0, 40.0);
    list.logo(badge);
    list.text(
        Rect::from_size(inner_x + 54.0, y + 9.0, inner_w - 54.0, 22.0),
        mochi_i18n::text("ui.welcome.brand_title"),
        TextStyle::Heading2,
        p.foreground,
    );
    y += 58.0;

    // 三个清晰主次入口：[新建知识空间]、[打开本地文件夹]、[体验墨池示例知识库]
    let btn_gap = 10.0_f32;
    let btn_w = (inner_w - btn_gap * 2.0) / 3.0;
    let btn_h = 68.0_f32;
    let actions = [
        (
            WelcomeHit::NewWorkspace,
            mochi_i18n::text("ui.welcome.action.new_workspace"),
            mochi_i18n::text("ui.welcome.action.new_workspace_hint"),
            Icon::FOLDER_PLUS,
            true,
        ),
        (
            WelcomeHit::OpenFolder,
            mochi_i18n::text("ui.welcome.action.open_folder"),
            mochi_i18n::text("ui.welcome.action.open_folder_hint"),
            Icon::FOLDER_OPEN,
            false,
        ),
        (
            WelcomeHit::OpenSample,
            mochi_i18n::text("ui.welcome.action.open_sample"),
            mochi_i18n::text("ui.welcome.action.open_sample_hint"),
            Icon::SPARKLES,
            false,
        ),
    ];
    for (idx, (hit, title, hint, icon, primary)) in actions.into_iter().enumerate() {
        let bx = inner_x + idx as f32 * (btn_w + btn_gap);
        let rect = Rect::from_size(bx, y, btn_w, btn_h);
        let hovered = model.hover == Some(hit);
        if primary {
            list.glass_button(rect, 8.0, p, hovered);
        } else {
            list.rounded_rect(
                rect,
                8.0,
                if hovered {
                    p.surface_muted
                } else {
                    p.background
                },
            );
            list.rounded_border(rect, 8.0, if hovered { p.accent } else { p.border });
        }
        let fg = if primary {
            p.button_foreground()
        } else {
            p.foreground
        };
        let sub = if primary {
            p.button_foreground()
        } else {
            p.muted
        };
        list.icon(
            Rect::from_size(rect.left + 12.0, rect.top + 12.0, 18.0, 18.0),
            icon,
            fg,
        );
        list.text(
            Rect::from_size(rect.left + 36.0, rect.top + 11.0, rect.width() - 44.0, 20.0),
            text::ellipsize(title, TextStyle::Label, rect.width() - 44.0),
            TextStyle::Label,
            fg,
        );
        list.text(
            Rect::from_size(rect.left + 12.0, rect.top + 38.0, rect.width() - 24.0, 18.0),
            text::ellipsize(hint, TextStyle::Caption, rect.width() - 24.0),
            TextStyle::Caption,
            sub,
        );
        layout.hits.push((rect, hit));
    }
    y += btn_h + 22.0;

    // 最近打开过的历史工作区列表
    list.text(
        Rect::from_size(inner_x, y, inner_w, 20.0),
        mochi_i18n::text("ui.welcome.recent_title"),
        TextStyle::Label,
        p.foreground,
    );
    y += 26.0;
    if recent_rows == 0 {
        let empty_box = Rect::from_size(inner_x, y, inner_w, 34.0);
        list.rounded_rect(empty_box, 6.0, p.background);
        list.text(
            Rect::from_size(
                empty_box.left + 12.0,
                empty_box.top + 8.0,
                inner_w - 24.0,
                18.0,
            ),
            mochi_i18n::text("ui.welcome.recent_empty"),
            TextStyle::Caption,
            p.muted,
        );
        y += 42.0;
    } else {
        for (idx, item) in model.recent.iter().take(4).enumerate() {
            let row = Rect::from_size(inner_x, y, inner_w, 38.0);
            let hit = WelcomeHit::RecentWorkspace(idx);
            let hovered = model.hover == Some(hit);
            list.rounded_rect(
                row,
                6.0,
                if hovered {
                    p.surface_muted
                } else {
                    p.background
                },
            );
            list.rounded_border(row, 6.0, if hovered { p.accent } else { p.border });
            list.icon(
                Rect::from_size(row.left + 10.0, row.top + 10.0, 18.0, 18.0),
                Icon::FOLDER,
                p.accent,
            );
            list.text(
                Rect::from_size(row.left + 34.0, row.top + 9.0, 140.0, 20.0),
                text::ellipsize(&item.name, TextStyle::Label, 140.0),
                TextStyle::Label,
                p.foreground,
            );
            list.text(
                Rect::from_size(row.left + 180.0, row.top + 10.0, row.width() - 236.0, 18.0),
                text::ellipsize(&item.path_display, TextStyle::Caption, row.width() - 236.0),
                TextStyle::Caption,
                p.muted,
            );
            list.text_aligned(
                Rect::from_size(row.right - 52.0, row.top + 10.0, 40.0, 18.0),
                mochi_i18n::text("ui.welcome.recent_open"),
                TextStyle::Caption,
                if hovered { p.accent } else { p.muted },
                Align::Trailing,
            );
            layout.hits.push((row, hit));
            y += 44.0;
        }
    }

    // 底部「浅色/深色主题 + 本机 CLI Agent 自动检测」引导
    let guide_top = (card.bottom - pad - 88.0).max(y + 10.0);
    let guide = Rect::from_size(inner_x, guide_top, inner_w, 88.0);
    list.rounded_rect(guide, 8.0, p.background);
    list.rounded_border(guide, 8.0, p.border);

    list.text(
        Rect::from_size(guide.left + 14.0, guide.top + 10.0, 160.0, 18.0),
        mochi_i18n::text("ui.welcome.quick_guide_theme"),
        TextStyle::Caption,
        p.muted,
    );

    let light_rect = Rect::from_size(guide.left + 14.0, guide.top + 34.0, 78.0, 32.0);
    let dark_rect = Rect::from_size(light_rect.right + 8.0, guide.top + 34.0, 78.0, 32.0);
    for (rect, hit, label, active) in [
        (
            light_rect,
            WelcomeHit::ThemeLight,
            mochi_i18n::text("ui.welcome.theme_light"),
            !model.dark,
        ),
        (
            dark_rect,
            WelcomeHit::ThemeDark,
            mochi_i18n::text("ui.welcome.theme_dark"),
            model.dark,
        ),
    ] {
        let hovered = model.hover == Some(hit);
        list.rounded_rect(
            rect,
            6.0,
            if active {
                p.accent
            } else if hovered {
                p.surface_muted
            } else {
                p.surface
            },
        );
        list.rounded_border(
            rect,
            6.0,
            if active || hovered {
                p.accent
            } else {
                p.border
            },
        );
        list.text_aligned(
            rect,
            label,
            TextStyle::Label,
            if active {
                p.button_foreground()
            } else {
                p.foreground
            },
            Align::Center,
        );
        layout.hits.push((rect, hit));
    }

    let agent_x = dark_rect.right + 22.0;
    list.text(
        Rect::from_size(
            agent_x,
            guide.top + 10.0,
            guide.right - agent_x - 86.0,
            18.0,
        ),
        mochi_i18n::text("ui.welcome.cli_agents_title"),
        TextStyle::Caption,
        p.muted,
    );
    let refresh_rect = Rect::from_size(guide.right - 78.0, guide.top + 8.0, 64.0, 22.0);
    let refresh_hover = model.hover == Some(WelcomeHit::RefreshAgents);
    list.rounded_rect(
        refresh_rect,
        5.0,
        if refresh_hover {
            p.surface_muted
        } else {
            p.surface
        },
    );
    list.rounded_border(refresh_rect, 5.0, p.border);
    list.text_aligned(
        refresh_rect,
        mochi_i18n::text("ui.welcome.cli_agents_refresh"),
        TextStyle::Caption,
        p.foreground,
        Align::Center,
    );
    layout.hits.push((refresh_rect, WelcomeHit::RefreshAgents));

    let mut chip_x = agent_x;
    let chip_y = guide.top + 36.0;
    for agent in model.agents.iter().take(4) {
        let tag = if agent.installed {
            format!("✓ {}", agent.label)
        } else {
            format!("○ {}", agent.label)
        };
        let cw = (text::measure(&tag, TextStyle::Caption) + 18.0).min(110.0);
        if chip_x + cw > guide.right - 10.0 {
            break;
        }
        let chip = Rect::from_size(chip_x, chip_y, cw, 28.0);
        list.rounded_rect(chip, 14.0, p.surface);
        list.rounded_border(
            chip,
            14.0,
            if agent.installed { p.accent } else { p.border },
        );
        list.text_aligned(
            chip,
            tag,
            TextStyle::Caption,
            if agent.installed { p.accent } else { p.muted },
            Align::Center,
        );
        chip_x += cw + 6.0;
    }

    layout
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welcome_card_lays_out_actions_recent_and_onboarding_inside_card() {
        let p = super::super::theme::configured_palette(false);
        let area = Rect::from_size(0.0, 0.0, 1280.0, 800.0);
        let recent = vec![
            RecentWorkspaceItem {
                name: "产品设计".into(),
                path_display: "D:\\Vaults\\Product".into(),
            },
            RecentWorkspaceItem {
                name: "个人笔记".into(),
                path_display: "D:\\Vaults\\Personal".into(),
            },
        ];
        let agents = vec![
            DetectedAgent {
                id: "claude",
                label: "Claude",
                installed: true,
            },
            DetectedAgent {
                id: "codex",
                label: "Codex",
                installed: false,
            },
        ];
        let model = WelcomeModel {
            recent: &recent,
            agents: &agents,
            dark: false,
            hover: None,
        };
        let mut list = DrawList::default();
        let layout = paint(&mut list, area, &model, &p);
        assert!(layout.card.left >= area.left && layout.card.right <= area.right);
        assert!(layout.card.top >= area.top && layout.card.bottom <= area.bottom);
        for expected in [
            WelcomeHit::NewWorkspace,
            WelcomeHit::OpenFolder,
            WelcomeHit::OpenSample,
            WelcomeHit::RecentWorkspace(0),
            WelcomeHit::RecentWorkspace(1),
            WelcomeHit::ThemeLight,
            WelcomeHit::ThemeDark,
            WelcomeHit::RefreshAgents,
        ] {
            let (r, _) = layout
                .hits
                .iter()
                .find(|(_, h)| *h == expected)
                .expect("expected welcome hit");
            assert!(r.left >= layout.card.left && r.right <= layout.card.right);
            assert!(r.top >= layout.card.top && r.bottom <= layout.card.bottom);
            assert_eq!(
                layout.hit((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0),
                Some(expected)
            );
        }
    }
}

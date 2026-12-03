//! 定义桌面卡片可编辑的偏好项及其控件和值。
use super::{
    chrome::{self, ButtonTone, CARD_PAD_X, CONTROL_RADIUS},
    Field, Hit, ModuleKind, State,
};
use crate::ui::{
    draw::{DrawList, TextStyle},
    icons::Icon,
    layout::Rect,
    text,
    theme::{self, Palette},
};
use mochi_core::desktop_cards::CompletedBehavior;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Names,
    Modified,
    Foreground,
    Background,
    Padding,
    SingleTitle,
    TabsLeft,
    TabsRatio,
    TabsDivider,
    #[allow(dead_code)]
    Dock,
    DockSpeed,
    #[allow(dead_code)]
    Pinned,
    Icons,
    Extensions,
    Numbers,
    Groups,
    HeadingSize,
    Grid,
    Columns,
    Rows,
    GridLines,
    GridHeight,
    ScheduleView,
    Completed,
    Checks,
    CalendarExpanded,
    ExpandLibraries,
}

pub fn settings(state: &State) -> Vec<Setting> {
    use Setting::*;
    if state.editor_tab == 0 {
        let mut list = vec![Padding, SingleTitle, TabsLeft, TabsRatio, TabsDivider];
        if state
            .selected_card_ref()
            .is_some_and(|c| c.appearance.edge_dock)
        {
            list.push(DockSpeed);
        }
        return list;
    }
    if state
        .selected_page_ref()
        .is_some_and(|p| super::model::interactive(p.module))
    {
        return vec![Foreground, Background];
    }
    if state
        .selected_page_ref()
        .is_some_and(|p| p.module == ModuleKind::Shortcuts)
    {
        return vec![
            Names, Columns, GridLines, GridHeight, Icons, Foreground, Background,
        ];
    }
    if state
        .selected_page_ref()
        .is_some_and(|p| p.module == ModuleKind::Folder)
    {
        return vec![
            Grid, Columns, Rows, GridLines, GridHeight, Names, Modified, Icons, Extensions,
            Numbers, Foreground, Background,
        ];
    }
    let mut rows = vec![];
    if let Some(page) = state.selected_page_ref() {
        match page.module {
            ModuleKind::Document
            | ModuleKind::Home
            | ModuleKind::Automations
            | ModuleKind::Favorites
            | ModuleKind::Recent
            | ModuleKind::Base
            | ModuleKind::Canvas
            | ModuleKind::Exam => rows.extend([Grid, Columns, Rows, GridLines, GridHeight]),
            ModuleKind::Schedule => rows.extend([
                ScheduleView,
                Completed,
                Checks,
                Groups,
                HeadingSize,
                CalendarExpanded,
            ]),
            ModuleKind::Inbox => rows.extend([Groups, HeadingSize]),
            ModuleKind::Knowledge => rows.push(ExpandLibraries),
            _ => {}
        }
    }
    if state.selected_page_ref().is_some_and(|p| {
        matches!(
            p.module,
            ModuleKind::Document
                | ModuleKind::Base
                | ModuleKind::Canvas
                | ModuleKind::Recent
                | ModuleKind::Favorites
                | ModuleKind::Exam
        )
    }) {
        rows.push(Modified);
    }
    rows.extend([Icons, Extensions, Numbers, Foreground, Background]);
    rows
}
pub fn count(state: &State) -> usize {
    settings(state).len()
        + if state
            .selected_page_ref()
            .is_some_and(|p| p.module == ModuleKind::Schedule && p.presentation.schedule_view == 2)
        {
            state.selected_page_ref().unwrap().presentation.groups.len() * 2 + 2
        } else {
            0
        }
}
fn is_stepper_setting(setting: Setting) -> bool {
    matches!(
        setting,
        Setting::Padding
            | Setting::TabsRatio
            | Setting::HeadingSize
            | Setting::Columns
            | Setting::Rows
            | Setting::GridHeight
    )
}

fn control_bounds(row: Rect) -> (f32, Rect) {
    let pad = if row.width() >= 260.0 {
        CARD_PAD_X
    } else {
        8.0
    };
    let ctrl_w = 138.0_f32.min((row.width() * 0.50).max(96.0));
    let ctrl_top = row.top + ((row.height() - 28.0) * 0.5).max(2.0);
    let ctrl = Rect::from_size(
        (row.right - pad - ctrl_w).max(row.left + pad + 1.0),
        ctrl_top,
        ctrl_w,
        28.0,
    );
    (pad, ctrl)
}

pub fn controls(state: &State, row: Rect, index: usize) -> Vec<(Rect, Hit)> {
    let (pad, ctrl) = control_bounds(row);
    let settings = settings(state);
    if let Some(setting) = settings.get(index) {
        if matches!(setting, Setting::Foreground | Setting::Background) {
            let bg = *setting == Setting::Background;
            let reset = Rect::from_size((ctrl.right - 28.0).max(ctrl.left), ctrl.top, 28.0, 28.0);
            let picker = Rect::new(
                ctrl.left,
                ctrl.top,
                (reset.left - 4.0).max(ctrl.left + 1.0),
                ctrl.bottom,
            );
            return vec![
                (picker, Hit::ItemColor(bg, None)),
                (reset, Hit::ResetItemColor(bg, None)),
            ];
        }
        if is_stepper_setting(*setting) {
            return vec![
                (
                    Rect::from_size(ctrl.left, ctrl.top, 28.0, 28.0),
                    Hit::Preference(*setting, -1),
                ),
                (
                    Rect::from_size(
                        (ctrl.right - 28.0).max(ctrl.left + 28.0),
                        ctrl.top,
                        28.0,
                        28.0,
                    ),
                    Hit::Preference(*setting, 1),
                ),
            ];
        }
        return vec![(ctrl, Hit::Preference(*setting, 1))];
    }
    let index = index - settings.len();
    let groups = state
        .selected_page_ref()
        .map_or(0, |p| p.presentation.groups.len());
    let input_top = row.top + ((row.height() - 30.0) * 0.5).max(2.0);
    if index < groups * 2 {
        let group = index / 2;
        let field = if index.is_multiple_of(2) {
            Field::GroupName(group)
        } else {
            Field::GroupRule(group)
        };
        let right_edge = if index.is_multiple_of(2) {
            row.right - pad - 34.0
        } else {
            row.right - pad
        };
        let mut hits = vec![(
            Rect::new(
                row.left + pad + 72.0,
                input_top,
                right_edge.max(row.left + pad + 74.0),
                input_top + 30.0,
            ),
            Hit::EditPreference(field),
        )];
        if index.is_multiple_of(2) {
            hits.push((
                Rect::from_size(row.right - pad - 28.0, input_top + 1.0, 28.0, 28.0),
                Hit::RemoveGroup(group),
            ));
        }
        return hits;
    }
    if index == groups * 2 {
        return vec![(
            Rect::from_size(row.left + pad, input_top, 148.0, 30.0),
            Hit::AddGroup,
        )];
    }
    vec![]
}
pub fn value(state: &State, setting: Setting) -> (&'static str, String) {
    use Setting::*;
    let card = state.selected_card_ref().unwrap();
    let a = &card.appearance;
    let p = &state.selected_page_ref().unwrap().presentation;
    let yes = |b| {
        if b {
            mochi_i18n::text("ui.desktop_cards.preference.show")
        } else {
            mochi_i18n::text("ui.desktop_cards.preference.hide")
        }
        .to_owned()
    };
    match setting {
        Names => (
            mochi_i18n::text("ui.desktop_cards.preference.show_names"),
            yes(p.show_names),
        ),
        Modified => (
            mochi_i18n::text("ui.desktop_cards.preference.show_modified"),
            yes(p.show_modified),
        ),
        Foreground => (
            mochi_i18n::text("ui.desktop_cards.preference.item_foreground"),
            p.item_foreground.map_or(
                mochi_i18n::text("ui.desktop_cards.preference.follow_appearance").into(),
                |c| format!("#{c:06X}"),
            ),
        ),
        Background => (
            mochi_i18n::text("ui.desktop_cards.preference.item_background"),
            p.item_background.map_or(
                mochi_i18n::text("ui.desktop_cards.preference.no_fill").into(),
                |c| format!("#{c:06X}"),
            ),
        ),
        Padding => (
            mochi_i18n::text("ui.desktop_cards.preference.item_padding"),
            format!("{} px", a.row_padding),
        ),
        SingleTitle => (
            mochi_i18n::text("ui.desktop_cards.preference.single_page_name"),
            yes(a.show_single_page_name),
        ),
        TabsLeft => (
            mochi_i18n::text("ui.desktop_cards.preference.page_position"),
            if a.tabs_left {
                mochi_i18n::text("ui.desktop_cards.preference.left")
            } else {
                mochi_i18n::text("ui.desktop_cards.preference.top")
            }
            .into(),
        ),
        TabsRatio => (
            mochi_i18n::text("ui.desktop_cards.preference.page_main_ratio"),
            if a.tabs_ratio == 0 {
                mochi_i18n::text("ui.desktop_cards.preference.automatic").into()
            } else {
                format!("{} : {}", a.tabs_ratio, 100 - a.tabs_ratio)
            },
        ),
        TabsDivider => (
            mochi_i18n::text("ui.desktop_cards.preference.page_divider"),
            yes(a.tabs_divider),
        ),
        Checks => (
            mochi_i18n::text("ui.desktop_cards.preference.completion_checkbox"),
            yes(p.show_checks),
        ),
        Completed => (
            mochi_i18n::text("ui.desktop_cards.preference.completed_behavior"),
            match state.selected_page_ref().unwrap().completed_behavior() {
                CompletedBehavior::Hide => {
                    mochi_i18n::text("ui.desktop_cards.preference.hide_completed")
                }
                CompletedBehavior::Strike => {
                    mochi_i18n::text("ui.desktop_cards.preference.strike_completed")
                }
                CompletedBehavior::Keep => {
                    mochi_i18n::text("ui.desktop_cards.preference.keep_completed")
                }
            }
            .into(),
        ),
        Dock => (
            mochi_i18n::text("ui.desktop_cards.preference.edge_dock"),
            if a.edge_dock {
                mochi_i18n::text("ui.desktop_cards.preference.on")
            } else {
                mochi_i18n::text("ui.desktop_cards.preference.off")
            }
            .into(),
        ),
        DockSpeed => (
            mochi_i18n::text("ui.desktop_cards.preference.dock_speed"),
            [
                mochi_i18n::text("ui.desktop_cards.preference.immediately"),
                mochi_i18n::text("ui.desktop_cards.preference.fast"),
                mochi_i18n::text("ui.desktop_cards.preference.slow"),
                mochi_i18n::text("ui.desktop_cards.preference.very_slow"),
            ][a.dock_speed.min(3) as usize]
                .into(),
        ),
        GridLines => (
            mochi_i18n::text("ui.desktop_cards.preference.grid_lines"),
            yes(p.grid_lines),
        ),
        GridHeight => (
            mochi_i18n::text("ui.desktop_cards.preference.grid_height"),
            if p.grid_height == 0 {
                mochi_i18n::text("ui.desktop_cards.preference.automatic").into()
            } else {
                format!("{} px", p.grid_height)
            },
        ),
        Pinned => (
            mochi_i18n::text("ui.desktop_cards.preference.pinned"),
            if a.pinned {
                mochi_i18n::text("ui.desktop_cards.preference.pinned_yes")
            } else {
                mochi_i18n::text("ui.desktop_cards.preference.pinned_no")
            }
            .into(),
        ),
        Icons => (
            mochi_i18n::text("ui.desktop_cards.preference.item_icons"),
            yes(p.show_icons),
        ),
        Extensions => (
            mochi_i18n::text("ui.desktop_cards.preference.file_extensions"),
            yes(p.show_extensions),
        ),
        Numbers => (
            mochi_i18n::text("ui.desktop_cards.preference.list_numbers"),
            yes(p.show_numbers),
        ),
        Groups => (
            mochi_i18n::text("ui.desktop_cards.preference.group_headings"),
            yes(p.show_groups),
        ),
        HeadingSize => (
            mochi_i18n::text("ui.desktop_cards.preference.heading_size"),
            format!("{} px", p.heading_size),
        ),
        Grid => (
            mochi_i18n::text("ui.desktop_cards.preference.layout"),
            if p.grid {
                mochi_i18n::text("ui.desktop_cards.preference.grid")
            } else {
                mochi_i18n::text("ui.desktop_cards.preference.list")
            }
            .into(),
        ),
        Columns => (
            mochi_i18n::text("ui.desktop_cards.preference.grid_columns"),
            p.columns.to_string(),
        ),
        Rows => (
            mochi_i18n::text("ui.desktop_cards.preference.grid_rows"),
            p.rows.to_string(),
        ),
        ScheduleView => (
            mochi_i18n::text("ui.desktop_cards.preference.schedule_view"),
            [
                mochi_i18n::text("ui.desktop_cards.preference.date_list"),
                mochi_i18n::text("ui.desktop_cards.preference.calendar_grid"),
                mochi_i18n::text("ui.desktop_cards.preference.custom_list"),
            ][p.schedule_view as usize]
                .into(),
        ),
        CalendarExpanded => (
            mochi_i18n::text("ui.desktop_cards.preference.calendar_week_height"),
            if p.calendar_expanded {
                mochi_i18n::text("ui.desktop_cards.preference.expand_to_fit")
            } else {
                mochi_i18n::text("ui.desktop_cards.preference.fixed_height")
            }
            .into(),
        ),
        ExpandLibraries => (
            mochi_i18n::text("ui.desktop_cards.preference.knowledge_base_click"),
            if p.expand_libraries {
                mochi_i18n::text("ui.desktop_cards.preference.expand_tree")
            } else {
                mochi_i18n::text("ui.desktop_cards.preference.open_knowledge_base")
            }
            .into(),
        ),
    }
}
pub fn change(state: &mut State, setting: Setting, delta: i8) {
    use Setting::*;
    let Some(card) = state.selected_card_mut() else {
        return;
    };
    let a = &mut card.appearance;
    match setting {
        Padding => a.row_padding = (a.row_padding as i16 + delta as i16).clamp(0, 64) as u8,
        SingleTitle => a.show_single_page_name = !a.show_single_page_name,
        TabsLeft => a.tabs_left = !a.tabs_left,
        TabsRatio => a.tabs_ratio = (a.tabs_ratio as i16 + delta as i16 * 5).clamp(0, 60) as u8,
        TabsDivider => a.tabs_divider = !a.tabs_divider,
        Dock => a.edge_dock = !a.edge_dock,
        DockSpeed => a.dock_speed = (a.dock_speed + 1) % 4,
        Pinned => a.pinned = !a.pinned,
        _ => {}
    }
    if let Some(page) = state.selected_page_mut() {
        let completed_behavior = page.completed_behavior();
        let p = &mut page.presentation;
        match setting {
            Completed => {
                p.completed_behavior = Some(match completed_behavior {
                    CompletedBehavior::Hide => CompletedBehavior::Strike,
                    CompletedBehavior::Strike => CompletedBehavior::Keep,
                    CompletedBehavior::Keep => CompletedBehavior::Hide,
                })
            }
            Names => p.show_names = !p.show_names,
            Modified => p.show_modified = !p.show_modified,
            Icons => p.show_icons = !p.show_icons,
            Checks => p.show_checks = !p.show_checks,
            Extensions => p.show_extensions = !p.show_extensions,
            Numbers => p.show_numbers = !p.show_numbers,
            Groups => p.show_groups = !p.show_groups,
            HeadingSize => {
                p.heading_size = (p.heading_size as i16 + delta as i16).clamp(8, 36) as u8
            }
            GridLines => p.grid_lines = !p.grid_lines,
            GridHeight => {
                p.grid_height = (p.grid_height as i32 + delta as i32 * 8).clamp(0, 600) as u16
            }
            Grid => p.grid = !p.grid,
            Columns => p.columns = (p.columns as i16 + delta as i16).clamp(1, 12) as u8,
            Rows => p.rows = (p.rows as i16 + delta as i16).clamp(1, 12) as u8,
            ScheduleView => p.schedule_view = (p.schedule_view + 1) % 3,
            CalendarExpanded => p.calendar_expanded = !p.calendar_expanded,
            ExpandLibraries => p.expand_libraries = !p.expand_libraries,
            _ => {}
        }
    }
    state.dirty = true;
}
pub fn paint(list: &mut DrawList, state: &mut State, row: Rect, index: usize, base_p: &Palette) {
    let p = &chrome::material_palette(base_p);
    let (pad, ctrl) = control_bounds(row);
    let total = count(state);
    let settings = settings(state);
    if let Some(setting) = settings.get(index) {
        let (label, value) = value(state, *setting);
        let label_right = (ctrl.left - 10.0).max(row.left + pad + 1.0);
        list.text(
            Rect::new(row.left + pad, row.top, label_right, row.bottom),
            text::ellipsize(
                label,
                TextStyle::Label,
                (label_right - row.left - pad).max(1.0),
            ),
            TextStyle::Label,
            p.foreground,
        );
        if matches!(setting, Setting::Foreground | Setting::Background) {
            let bg = *setting == Setting::Background;
            let reset = Rect::from_size((ctrl.right - 28.0).max(ctrl.left), ctrl.top, 28.0, 28.0);
            let picker = Rect::new(
                ctrl.left,
                ctrl.top,
                (reset.left - 4.0).max(ctrl.left + 1.0),
                ctrl.bottom,
            );
            let picker_hit = Hit::ItemColor(bg, None);
            let reset_hit = Hit::ResetItemColor(bg, None);
            let picker_hot = state.hover == Some(picker_hit) || state.focused == Some(picker_hit);
            let dark = theme::is_dark(p);
            list.rounded_rect_alpha(
                picker,
                CONTROL_RADIUS,
                if dark { p.surface_elevated } else { 0xffffff },
                if dark { 0.86 } else { 0.92 },
            );
            list.rounded_border(
                picker,
                CONTROL_RADIUS,
                chrome::control_border_color(p, picker_hot),
            );
            let presentation = &state.selected_page_ref().unwrap().presentation;
            let color = if bg {
                presentation.item_background
            } else {
                presentation.item_foreground
            };
            let swatch = Rect::from_size(picker.left + 6.0, picker.top + 6.0, 16.0, 16.0);
            if let Some(c) = color {
                list.rounded_rect(swatch, 4.0, c);
            } else {
                list.rounded_rect_alpha(swatch, 4.0, p.foreground, 0.08);
            }
            list.rounded_border(swatch, 4.0, chrome::control_border_color(p, false));
            list.text(
                Rect::new(
                    swatch.right + 6.0,
                    picker.top,
                    (picker.right - 6.0).max(swatch.right + 7.0),
                    picker.bottom,
                ),
                text::ellipsize(
                    &value,
                    TextStyle::Caption,
                    (picker.right - swatch.right - 12.0).max(1.0),
                ),
                TextStyle::Caption,
                p.foreground,
            );
            chrome::button(
                list,
                reset,
                Some(Icon::ROTATE_CCW),
                "",
                ButtonTone::Secondary,
                state.hover == Some(reset_hit),
                state.focused == Some(reset_hit),
                p,
            );
        } else if is_stepper_setting(*setting) {
            let minus = Rect::from_size(ctrl.left, ctrl.top, 28.0, 28.0);
            let plus = Rect::from_size(
                (ctrl.right - 28.0).max(ctrl.left + 28.0),
                ctrl.top,
                28.0,
                28.0,
            );
            let minus_hit = Hit::Preference(*setting, -1);
            let plus_hit = Hit::Preference(*setting, 1);
            chrome::stepper(
                list,
                ctrl,
                minus,
                plus,
                &value,
                state.hover == Some(minus_hit) || state.focused == Some(minus_hit),
                state.hover == Some(plus_hit) || state.focused == Some(plus_hit),
                p,
            );
        } else {
            let hit = Hit::Preference(*setting, 1);
            chrome::select_pill(
                list,
                ctrl,
                &value,
                state.hover == Some(hit),
                state.focused == Some(hit),
                p,
            );
        }
        if index + 1 < total {
            list.hline(
                row.left + pad,
                row.right - pad,
                row.bottom,
                theme::mix(p.border, p.surface, 0.35),
            );
        }
        return;
    }
    for (r, hit) in controls(state, row, index) {
        match hit {
            Hit::EditPreference(field) => {
                let (label, value_str) = match field {
                    Field::GroupName(i) => (
                        mochi_i18n::text("ui.desktop_cards.preference.group_name"),
                        state.selected_page_ref().unwrap().presentation.groups[i]
                            .name
                            .clone(),
                    ),
                    Field::GroupRule(i) => (
                        mochi_i18n::text("ui.desktop_cards.preference.rule"),
                        state.selected_page_ref().unwrap().presentation.groups[i]
                            .rule
                            .clone(),
                    ),
                    _ => continue,
                };
                list.text(
                    Rect::new(
                        row.left + pad,
                        row.top,
                        (r.left - 6.0).max(row.left + pad + 1.0),
                        row.bottom,
                    ),
                    label,
                    TextStyle::Caption,
                    p.muted,
                );
                let focused = state.focus_field == Some(field);
                let hovered = state.is_hovered(hit, r);
                chrome::input_well(list, r, focused, hovered, p);
                if focused {
                    state.preference_text.paint(
                        list,
                        r,
                        true,
                        p,
                        chrome::bare_field_look(8.0, 8.0, None),
                    );
                } else {
                    list.text(
                        Rect::new(r.left + 8.0, r.top, r.right - 8.0, r.bottom),
                        text::ellipsize(&value_str, TextStyle::Label, (r.width() - 16.0).max(1.0)),
                        TextStyle::Label,
                        p.foreground,
                    );
                }
            }
            Hit::RemoveGroup(_) => chrome::button(
                list,
                r,
                Some(Icon::X),
                "",
                ButtonTone::DangerSoft,
                state.is_hovered(hit, r),
                state.focused == Some(hit),
                p,
            ),
            Hit::AddGroup => chrome::button(
                list,
                r,
                Some(Icon::PLUS),
                mochi_i18n::text("ui.desktop_cards.preference.add_group")
                    .trim_start_matches(['+', ' ']),
                ButtonTone::AccentSoft,
                state.is_hovered(hit, r),
                state.focused == Some(hit),
                p,
            ),
            _ => {}
        }
    }
    if index
        == settings.len() + state.selected_page_ref().unwrap().presentation.groups.len() * 2 + 1
    {
        list.text(
            Rect::new(
                row.left + pad,
                row.top + 2.0,
                row.right - pad,
                row.bottom + 8.0,
            ),
            mochi_i18n::text("ui.desktop_cards.preference.rule_help"),
            TextStyle::Caption,
            p.muted,
        );
    }
}

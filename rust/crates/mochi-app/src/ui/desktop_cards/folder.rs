//! 桌面卡片本地文件夹映射页的配置控件。
use super::{
    chrome::{self, ButtonTone},
    *,
};
use crate::ui::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Edges,
    theme::{self, Palette},
};
use mochi_core::desktop_cards::folder::FolderSort;

const INPUT_HEIGHT: f32 = 32.0;
const OPTION_HEIGHT: f32 = 46.0;

fn option_columns(area: Rect, count: usize) -> usize {
    if count > 1 && area.width() >= 520.0 {
        2
    } else {
        1
    }
}

fn path_rect(area: Rect) -> Rect {
    Rect::new(
        area.left,
        area.top + 20.0,
        area.right - 78.0,
        area.top + 20.0 + INPUT_HEIGHT,
    )
}

fn choose_rect(area: Rect) -> Rect {
    Rect::new(
        area.right - 72.0,
        area.top + 20.0,
        area.right,
        area.top + 20.0 + INPUT_HEIGHT,
    )
}

fn filter_rect(area: Rect) -> Rect {
    Rect::new(
        area.left,
        area.top + 77.0,
        area.right,
        area.top + 77.0 + INPUT_HEIGHT,
    )
}

fn sort_rect(area: Rect) -> Rect {
    Rect::new(
        area.left,
        area.top + 137.0,
        area.left + (area.width() * 0.5).min(170.0),
        area.top + 169.0,
    )
}

fn hidden_rect(area: Rect) -> Rect {
    Rect::new(
        area.left + area.width() * 0.5 + 8.0,
        area.top + 137.0,
        area.right,
        area.top + 169.0,
    )
}

fn options_top(area: Rect) -> f32 {
    area.top + 197.0
}

fn option_rect(area: Rect, index: usize, count: usize) -> Rect {
    let columns = option_columns(area, count);
    let width = (area.width() - (columns as f32 - 1.0) * 8.0) / columns as f32;
    let top = options_top(area) - 2.0 + (index / columns) as f32 * OPTION_HEIGHT;
    Rect::from_size(
        area.left + (index % columns) as f32 * (width + 8.0),
        top,
        width,
        40.0,
    )
}

fn options(_state: &State) -> Vec<mochi_core::desktop_cards::ModuleOption> {
    model::fields_for(ModuleKind::Folder)
}

pub(super) fn height(state: &State, area: Rect) -> f32 {
    let fields = options(state);
    let columns = option_columns(area, fields.len());
    options_top(area) - area.top + fields.len().div_ceil(columns) as f32 * OPTION_HEIGHT + 6.0
}

pub(super) fn controls(state: &State, area: Rect) -> Vec<(Rect, Hit)> {
    let top = area.top - state.options_scroll;
    let area = Rect::new(area.left, top, area.right, top + area.height());
    let mut controls = vec![
        (path_rect(area), Hit::EditPreference(Field::FolderPath)),
        (choose_rect(area), Hit::FolderChoose),
        (filter_rect(area), Hit::EditPreference(Field::FolderFilter)),
        (sort_rect(area), Hit::FolderSort),
        (hidden_rect(area), Hit::FolderToggleHidden),
    ];
    let fields = options(state);
    controls.extend(
        fields
            .iter()
            .enumerate()
            .map(|(index, _)| (option_rect(area, index, fields.len()), Hit::Option(index))),
    );
    controls
}

pub(super) fn paint(list: &mut DrawList, state: &mut State, area: Rect, p: &Palette) {
    let Some(page) = state.selected_page_ref().cloned() else {
        return;
    };
    let clip = area;
    let top = area.top - state.options_scroll;
    let area = Rect::new(area.left, top, area.right, top + area.height());
    list.push_clip(clip);

    list.text(
        Rect::new(area.left, area.top, area.right, area.top + 18.0),
        mochi_i18n::text("ui.desktop_cards.folder.path"),
        TextStyle::Caption,
        p.muted,
    );
    paint_input(
        list,
        state,
        path_rect(area),
        Field::FolderPath,
        &page.folder.path,
        mochi_i18n::text("ui.desktop_cards.folder.path_empty"),
        p,
    );
    let choose_r = choose_rect(area);
    chrome::button(
        list,
        choose_r,
        Some(Icon::FOLDER_OPEN),
        mochi_i18n::text("ui.desktop_cards.folder.choose"),
        ButtonTone::AccentSoft,
        state.hover == Some(Hit::FolderChoose),
        state.focused == Some(Hit::FolderChoose),
        p,
    );

    list.text(
        Rect::new(area.left, area.top + 57.0, area.right, area.top + 75.0),
        mochi_i18n::text("ui.desktop_cards.folder.name_contains"),
        TextStyle::Caption,
        p.muted,
    );
    paint_input(
        list,
        state,
        filter_rect(area),
        Field::FolderFilter,
        &page.folder.filter,
        mochi_i18n::text("ui.desktop_cards.folder.filter_placeholder"),
        p,
    );

    list.text(
        Rect::new(area.left, area.top + 116.0, area.right, area.top + 137.0),
        mochi_i18n::text("ui.desktop_cards.folder.sort_visibility"),
        TextStyle::Caption,
        p.muted,
    );
    chrome::select_pill(
        list,
        sort_rect(area),
        &mochi_i18n::message(
            "ui.desktop_cards.folder.sort_label",
            &[(
                "sort",
                mochi_i18n::text(match page.folder.sort {
                    FolderSort::Name => "ui.desktop_cards.folder.sort_name",
                    FolderSort::Modified => "ui.desktop_cards.folder.sort_modified",
                    FolderSort::Type => "ui.desktop_cards.folder.sort_type",
                    FolderSort::Manual => "ui.desktop_cards.folder.sort_manual",
                })
                .to_owned(),
            )],
        ),
        state.hover == Some(Hit::FolderSort),
        state.focused == Some(Hit::FolderSort),
        p,
    );
    chrome::check_pill(
        list,
        hidden_rect(area),
        mochi_i18n::text("ui.desktop_cards.folder.show_hidden"),
        page.folder.show_hidden,
        state.hover == Some(Hit::FolderToggleHidden),
        state.focused == Some(Hit::FolderToggleHidden),
        p,
    );

    let fields = options(state);
    if !fields.is_empty() {
        list.text(
            Rect::new(area.left, area.top + 174.0, area.right, area.top + 194.0),
            mochi_i18n::text("ui.desktop_cards.folder.contents"),
            TextStyle::Caption,
            p.muted,
        );
    }
    let dark = theme::is_dark(p);
    for (index, field) in fields.iter().enumerate() {
        let rect = option_rect(area, index, fields.len());
        let selected = page.selected(&field.key);
        let hovered = state.hover == Some(Hit::Option(index));
        let fill = if selected {
            theme::mix(
                p.accent,
                if dark { p.surface_elevated } else { 0xffffff },
                0.08,
            )
        } else if hovered {
            theme::mix(
                p.foreground,
                if dark { p.surface_elevated } else { 0xffffff },
                0.05,
            )
        } else if dark {
            p.surface_elevated
        } else {
            0xffffff
        };
        list.rounded_rect_alpha(rect, 7.0, fill, if dark { 0.84 } else { 0.90 });
        list.rounded_border(
            rect,
            7.0,
            if selected {
                theme::mix(p.accent, p.border, 0.48)
            } else {
                chrome::card_border_color(p)
            },
        );
        let box_ = Rect::from_size(rect.left + 10.0, rect.top + 11.0, 18.0, 18.0);
        if selected {
            list.rounded_rect(box_, 4.0, p.accent);
            list.icon_centered(box_, Icon::CHECK, 12.0, chrome::on_accent_color(p));
        } else {
            list.rounded_rect_alpha(box_, 4.0, p.foreground, 0.05);
            list.rounded_border(box_, 4.0, chrome::control_border_color(p, hovered));
        }
        list.text_run(
            Rect::new(
                rect.left + 36.0,
                rect.top + 4.0,
                rect.right - 8.0,
                rect.top + 22.0,
            ),
            &field.label,
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            crate::ui::text::Emphasis::Bold,
        );
        list.text(
            Rect::new(
                rect.left + 36.0,
                rect.top + 22.0,
                rect.right - 8.0,
                rect.bottom - 2.0,
            ),
            crate::ui::text::ellipsize(&field.description, TextStyle::Caption, rect.width() - 44.0),
            TextStyle::Caption,
            p.muted,
        );
    }
    list.pop_clip();
}

pub(super) fn paint_input(
    list: &mut DrawList,
    state: &mut State,
    rect: Rect,
    field: Field,
    value: &str,
    placeholder: &str,
    p: &Palette,
) {
    let focused = state.focus_field == Some(field);
    let hovered = state.hover == Some(Hit::EditPreference(field));
    chrome::input_well(list, rect, focused, hovered, p);
    if focused {
        state
            .preference_text
            .paint(list, rect, true, p, chrome::bare_field_look(8.0, 8.0, None));
    } else {
        let shown = if value.is_empty() { placeholder } else { value };
        list.text(
            rect.inset(Edges::xy(8.0, 0.0)),
            crate::ui::text::ellipsize(shown, TextStyle::Label, (rect.width() - 16.0).max(1.0)),
            TextStyle::Label,
            if value.is_empty() {
                p.muted
            } else {
                p.foreground
            },
        );
    }
}

use super::*;
use crate::ui::{
    draw::{DrawList, TextStyle},
    layout::Rect,
    theme::Palette,
};

pub(super) fn enabled(module: ModuleKind) -> bool {
    module == ModuleKind::Search
}
pub(super) fn controls(state: &State, area: Rect) -> Vec<(Rect, Hit)> {
    if state.selected_page_ref().is_some_and(|p| enabled(p.module)) {
        vec![(
            Rect::from_size(area.left, area.top + 26.0, area.width(), 36.0),
            Hit::EditPreference(Field::Utility),
        )]
    } else {
        vec![]
    }
}
pub(super) fn paint(list: &mut DrawList, state: &mut State, area: Rect, p: &Palette) {
    let Some(page) = state.selected_page_ref().cloned() else {
        return;
    };
    let label = mochi_i18n::text("ui.desktop_cards.utility.search_query");
    list.push_clip(area);
    list.text(
        Rect::from_size(area.left, area.top, area.width(), 22.0),
        label,
        TextStyle::Caption,
        p.muted,
    );
    super::folder::paint_input(
        list,
        state,
        Rect::from_size(area.left, area.top + 26.0, area.width(), 36.0),
        Field::Utility,
        &page.utility.query,
        mochi_i18n::text("ui.desktop_cards.utility.content"),
        p,
    );
    let hint = mochi_i18n::text("ui.desktop_cards.utility.search_help");
    for (index, runs) in crate::ui::text::wrap_source(hint, TextStyle::Body, area.width().max(1.0))
        .into_iter()
        .enumerate()
    {
        let line = runs.into_iter().map(|run| run.text).collect::<String>();
        list.text(
            Rect::from_size(
                area.left,
                area.top + 78.0 + index as f32 * 24.0,
                area.width(),
                24.0,
            ),
            line,
            TextStyle::Body,
            p.muted,
        );
    }
    list.pop_clip();
}

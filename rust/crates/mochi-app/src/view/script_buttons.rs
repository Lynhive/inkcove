use super::*;
impl DocPane {
    pub fn script_button_delete_rect(row: Rect) -> Rect {
        let button = row.inset(crate::ui::layout::Edges::xy(4.0, 5.0));
        Rect::from_size(
            (button.right - 28.0).max(button.left),
            button.top + 4.0,
            24.0,
            24.0,
        )
    }

    pub fn script_buttons(
        &self,
        area: Rect,
        scroll: f32,
    ) -> Vec<(std::ops::Range<usize>, Rect, String)> {
        self.live
            .parsed
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(index, b)| {
                let document::Block::Code { lang, lines } = &b.block else {
                    return None;
                };
                if !lang.eq_ignore_ascii_case("mochi-button") {
                    return None;
                }
                let header =
                    self.live.layout.lines_for_block(index).iter().find(|l| {
                        matches!(l.decoration, document::Decoration::CodeHeader { .. })
                    })?;
                let label = serde_json::from_str::<serde_json::Value>(&lines.join("\n"))
                    .ok()
                    .and_then(|v| v["label"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| {
                        mochi_i18n::text("app.document.script_button_default").into()
                    });
                let top = area.top + header.y - scroll;
                Some((
                    b.start..b.end,
                    Rect::new(
                        area.left + crate::ui::editor_preferences::current().padding_left,
                        top,
                        area.right - 12.0,
                        top + 42.0,
                    ),
                    label,
                ))
            })
            .collect()
    }
}

use super::*;

use crate::ui::draw::DrawCmd;
use crate::ui::theme;

const AREA: Rect = Rect {
    left: 480.0,
    top: 68.0,
    right: 1200.0,
    bottom: 776.0,
};

/// 把一行的 run 拼回纯文本，便于断言。
fn plain(line: &LaidOutLine) -> String {
    line.runs.iter().map(|r| r.text.as_str()).collect()
}

fn texts(list: &DrawList) -> Vec<String> {
    list.cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn text_payloads_in_window(list: &DrawList, window: Rect) -> Vec<String> {
    list.cmds()
        .iter()
        .filter_map(|command| match command {
            DrawCmd::Text { rect, text, .. } if !rect.intersect(&window).is_empty() => {
                Some(text.clone())
            }
            _ => None,
        })
        .collect()
}

struct PreferencesGuard(super::super::editor_preferences::Preferences);

impl Drop for PreferencesGuard {
    fn drop(&mut self) {
        super::super::editor_preferences::set(self.0.clone());
    }
}

fn electron_spacing_preferences() -> PreferencesGuard {
    let old = super::super::editor_preferences::current();
    let mut prefs = old.clone();
    prefs.live_line_source = false;
    prefs.paragraph_spacing = 8.0;
    prefs.block_spacing = 20.0;
    prefs.list_spacing = 4.0;
    super::super::editor_preferences::set(prefs);
    PreferencesGuard(old)
}

mod editor_layout_tests;
mod markdown_tests;
mod painting_tests;
mod table_image_tests;

#[path = "layout_cache_tests.rs"]
mod layout_cache_tests;

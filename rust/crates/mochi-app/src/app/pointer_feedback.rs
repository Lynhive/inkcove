//! 通用控件指针悬停与按压视觉反馈，不改变各控件原有的触发行为。
use super::*;
use windows::Win32::UI::WindowsAndMessaging::{IDC_ARROW, IDC_HAND, IDC_IBEAM};

#[cfg(test)]
mod tests;

impl App {
    pub fn on_control_pointer_up(&mut self) -> bool {
        self.window_motion.release()
    }

    pub(super) fn clear_control_hover(&mut self) -> bool {
        let mut changed = self.side.hover.take().is_some()
            | self.side.action_hover.take().is_some()
            | self.toolbar_hover.take().is_some()
            | self.caption_hover.take().is_some()
            | self.viewer_hover.take().is_some()
            | self.state.right_toolbar_hover.take().is_some()
            | self.agent.hover.take().is_some()
            | self.agent.nav_hover.take().is_some()
            | self.marketplace.view.hover.take().is_some()
            | self.views.inbox.hover.take().is_some()
            | self.views.templates.hover.take().is_some()
            | self.ai.workspace.hover.take().is_some()
            | self.ai.workspace.control_hover.take().is_some()
            | self.clear_workspace_header_hover();
        if let Some(search) = self.overlays.search.as_mut() {
            changed |= search.clear_hover();
        }
        if let Some(find) = self.find.as_mut() {
            changed |= find.hover.take().is_some();
        }
        if let Some(picker) = self.overlays.object_picker.as_mut() {
            changed |= picker.state.hover.take().is_some();
        }
        if let Some(dialog) = self.overlays.mapped_folder.as_mut() {
            changed |= dialog.hover.take().is_some();
        }
        if let Some(form) = self.overlays.export_form.as_mut() {
            changed |= form.hover.take().is_some();
        }
        if let Some(picker) = self.overlays.template_picker.as_mut() {
            changed |= picker.hover.take().is_some();
        }
        if let Some(dialog) = self.overlays.dialog.as_mut() {
            changed |= dialog.set_hover(
                self.renderer.viewport(),
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            );
        }
        changed |= self
            .home
            .set_hover(self.editor_area, f32::NEG_INFINITY, f32::NEG_INFINITY);
        changed
    }

    pub(super) fn control_feedback_rect(&mut self, x: f32, y: f32) -> Option<Rect> {
        if self.toast_overlay_blocks_pointer(x, y) {
            return self.toast_overlay_feedback_rect(x, y);
        }
        let viewport = self.renderer.viewport();
        match self.top_overlay_layer() {
            Some(overlays::Layer::AgendaRead) => {
                use crate::ui::agenda::{panel, Hit};
                return self.sched.inspector_layout.hit(x, y).and_then(|hit| {
                    if matches!(hit, Hit::Panel(panel::Hit::Field(_))) {
                        None
                    } else {
                        self.sched.inspector_layout.rect_of(&hit)
                    }
                });
            }
            Some(overlays::Layer::Dialog) => {
                let dialog = self.overlays.dialog.as_ref().unwrap();
                let (_, _, _, buttons, close) = dialog.parts(viewport);
                return std::iter::once(close)
                    .chain(buttons)
                    .find(|rect| rect.contains(x, y));
            }
            Some(overlays::Layer::MappedFolder) => {
                return self
                    .overlays
                    .mapped_folder
                    .as_ref()
                    .unwrap()
                    .feedback_rect(viewport, x, y)
            }
            Some(overlays::Layer::Export) => {
                return self
                    .overlays
                    .export_form
                    .as_ref()
                    .unwrap()
                    .feedback_rect(viewport, x, y)
            }
            Some(overlays::Layer::Search) => {
                return self.overlays.search.as_ref().unwrap().feedback_rect(
                    &self.overlays.search_layout,
                    x,
                    y,
                )
            }
            Some(overlays::Layer::Settings) | None => {}
            Some(overlays::Layer::Wiki) => {
                if self
                    .wiki_suggestions
                    .suggestion
                    .as_ref()
                    .unwrap()
                    .menu
                    .rect
                    .contains(x, y)
                {
                    return None;
                }
            }
            Some(_) => return None,
        }
        if let Some(rect) = self.window_hover_rect(x, y) {
            return Some(rect);
        }
        if self.overlays.settings_overlay.is_some() {
            return None;
        }
        if self.find.is_some() && self.find_layout.hit(x, y).is_some() {
            let hit = self.find_control_hit(x, y)?;
            return self
                .find_layout
                .entries
                .iter()
                .find(|(_, h)| *h == hit)
                .map(|(r, _)| *r);
        }
        let chrome = self.build_chrome();
        if let Some(panel) = chrome.toolbar_button_hit(&self.state, x, y) {
            return chrome.toolbar_button_rect(&self.state, panel);
        }
        if chrome.hit(x, y) == Some(NodeKey::Sidebar) {
            if self.state.view == WorkspaceView::MochiAi {
                let hit = self.ai.workspace_side.hit(x, y)?;
                return self
                    .ai
                    .workspace_side
                    .entries
                    .iter()
                    .find(|(_, entry)| *entry == hit && !matches!(entry, ai_workspace::Hit::Query))
                    .map(|(rect, _)| *rect);
            }
            let hit = self.side.layout.hit(x, y)?;
            return matches!(
                hit,
                SidebarHit::Title
                    | SidebarHit::Back
                    | SidebarHit::ExpandAll
                    | SidebarHit::Refresh
                    | SidebarHit::SearchClear
            )
            .then(|| self.side.layout.rect_of(hit))
            .flatten();
        }
        if self.toolbar_area.contains(x, y)
            && self.content() == MainContent::Document
            && self.active_doc_lens() == crate::ui::doc_lens::DocLens::Manuscript
        {
            return self
                .toolbar_layout()
                .entries
                .into_iter()
                .find(|(rect, hit)| rect.contains(x, y) && self.toolbar_hit_enabled(*hit))
                .map(|(rect, _)| rect);
        }
        None
    }

    pub(super) fn specialized_dialog_cursor(&self, x: f32, y: f32) -> Option<PCWSTR> {
        let viewport = self.renderer.viewport();
        if let Some(dialog) = self
            .overlays
            .mapped_folder
            .as_ref()
            .filter(|_| self.top_overlay_layer() == Some(overlays::Layer::MappedFolder))
        {
            return Some(match dialog.hit(viewport, x, y) {
                mapped_folder::Hit::Name
                | mapped_folder::Hit::Include
                | mapped_folder::Hit::Exclude => IDC_IBEAM,
                mapped_folder::Hit::Close
                | mapped_folder::Hit::Source
                | mapped_folder::Hit::Advanced
                | mapped_folder::Hit::Help
                | mapped_folder::Hit::Cancel
                | mapped_folder::Hit::Create => IDC_HAND,
                _ => IDC_ARROW,
            });
        }
        if let Some(form) = self
            .overlays
            .export_form
            .as_ref()
            .filter(|_| self.top_overlay_layer() == Some(overlays::Layer::Export))
        {
            return Some(if form.feedback_rect(viewport, x, y).is_some() {
                IDC_HAND
            } else {
                IDC_ARROW
            });
        }
        if let Some(search) = self
            .overlays
            .search
            .as_ref()
            .filter(|_| self.top_overlay_layer() == Some(overlays::Layer::Search))
        {
            return Some(match self.overlays.search_layout.hit(x, y) {
                SearchHit::Input => IDC_IBEAM,
                SearchHit::Inside | SearchHit::Backdrop => IDC_ARROW,
                SearchHit::SaveQuery if search.query.text().trim().is_empty() => IDC_ARROW,
                _ => IDC_HAND,
            });
        }
        None
    }

    pub(super) fn find_control_hit(&self, x: f32, y: f32) -> Option<findbar::Hit> {
        use findbar::Hit;
        let find = self.find.as_ref()?;
        self.find_layout.hit(x, y).filter(|hit| match hit {
            Hit::Query | Hit::Replacement | Hit::Inside => false,
            Hit::Prev | Hit::Next | Hit::ReplaceOne | Hit::ReplaceAll => !find.matches.is_empty(),
            _ => true,
        })
    }
}
